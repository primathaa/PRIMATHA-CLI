#!/usr/bin/env node
"use strict";

const fs = require("fs");
const path = require("path");
const os = require("os");
const https = require("https");
const { execFileSync } = require("child_process");

const pkg = require("../package.json");
const REPO = process.env.PRMTH_REPO || "primathaa/PRIMATHA-CLI";
const VERSION = pkg.version;
const NATIVE_DIR = path.join(__dirname, "native");

const TARGET_MAP = {
  "linux:x64": { asset: "prmth-linux-x64.tar.gz", ext: "tar.gz" },
  "darwin:arm64": { asset: "prmth-darwin-arm64.tar.gz", ext: "tar.gz" },
  "darwin:x64": { asset: "prmth-darwin-x64.tar.gz", ext: "tar.gz" },
  "win32:x64": { asset: "prmth-win32-x64.zip", ext: "zip" },
};

function download(url, dest, redirects = 5) {
  return new Promise((resolve, reject) => {
    if (redirects <= 0) return reject(new Error("Too many redirects"));
    https
      .get(url, { headers: { "User-Agent": `prmth-installer/${VERSION}` } }, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
          res.resume();
          return resolve(download(res.headers.location, dest, redirects - 1));
        }
        if (res.statusCode !== 200) {
          res.resume();
          return reject(new Error(`HTTP ${res.statusCode} downloading ${url}`));
        }
        const out = fs.createWriteStream(dest);
        res.pipe(out);
        out.on("finish", () => out.close(resolve));
        out.on("error", reject);
      })
      .on("error", reject);
  });
}

function copyBundledSkills() {
  const srcSkills = path.join(__dirname, "..", "skills");
  if (!fs.existsSync(srcSkills)) return;
  const primathaHome = process.env.PRIMATHA_HOME || path.join(os.homedir(), ".primatha");
  const dstSkills = path.join(primathaHome, "skills");
  fs.mkdirSync(dstSkills, { recursive: true });
  for (const entry of fs.readdirSync(srcSkills)) {
    const src = path.join(srcSkills, entry);
    const dst = path.join(dstSkills, entry);
    if (!fs.existsSync(dst)) {
      fs.cpSync(src, dst, { recursive: true });
    }
  }
}

async function main() {
  if (process.env.PRMTH_SKIP_DOWNLOAD === "1") {
    return;
  }

  fs.mkdirSync(NATIVE_DIR, { recursive: true });
  const isWin = process.platform === "win32";
  const binName = isWin ? "prmth.exe" : "prmth";
  const binPath = path.join(NATIVE_DIR, binName);

  const key = `${process.platform}:${process.arch}`;
  const target = TARGET_MAP[key];

  let installed = false;
  if (target) {
    const url = `https://github.com/${REPO}/releases/download/v${VERSION}/${target.asset}`;
    const tmpArchive = path.join(os.tmpdir(), `prmth-${VERSION}-${Date.now()}.${target.ext}`);
    try {
      console.log(`[prmth] Downloading ${target.asset} (v${VERSION})...`);
      await download(url, tmpArchive);
      if (target.ext === "tar.gz") {
        execFileSync("tar", ["-xzf", tmpArchive, "-C", NATIVE_DIR], { stdio: "inherit" });
      } else {
        execFileSync(
          "powershell",
          [
            "-NoProfile",
            "-Command",
            `Expand-Archive -Path '${tmpArchive}' -DestinationPath '${NATIVE_DIR}' -Force`,
          ],
          { stdio: "inherit" }
        );
      }
      // Normalize extracted binary name if archive shipped `primatha` instead of `prmth`
      const altBin = path.join(NATIVE_DIR, isWin ? "primatha.exe" : "primatha");
      if (!fs.existsSync(binPath) && fs.existsSync(altBin)) {
        fs.renameSync(altBin, binPath);
      }
      if (!isWin && fs.existsSync(binPath)) {
        fs.chmodSync(binPath, 0o755);
      }
      installed = fs.existsSync(binPath);
    } catch (err) {
      console.warn(`[prmth] Prebuilt download failed (${err.message}); checking local source build fallback...`);
    } finally {
      if (fs.existsSync(tmpArchive)) fs.unlinkSync(tmpArchive);
    }
  }

  // Fallback: if installed directly from git source and Cargo is present, compile locally
  if (!installed && fs.existsSync(path.join(__dirname, "..", "Cargo.toml"))) {
    try {
      console.log("[prmth] Building from Rust source via cargo...");
      execFileSync("cargo", ["build", "--release"], {
        cwd: path.join(__dirname, ".."),
        stdio: "inherit",
      });
      const built = path.join(__dirname, "..", "target", "release", isWin ? "primatha.exe" : "primatha");
      if (fs.existsSync(built)) {
        fs.copyFileSync(built, binPath);
        if (!isWin) fs.chmodSync(binPath, 0o755);
        installed = true;
      }
    } catch (err) {
      console.error("[prmth] Cargo fallback failed:", err.message);
    }
  }

  if (!installed) {
    console.error(
      `[prmth] Could not install binary for ${key}.\n` +
        `Please check https://github.com/${REPO}/releases or build with Rust: cargo install --git https://github.com/${REPO}`
    );
    process.exit(1);
  }

  try {
    copyBundledSkills();
  } catch (_) {
    // Non-fatal
  }
  console.log("[prmth] Installed successfully! Run `prmth` or `primatha` to start.");
}

main();
