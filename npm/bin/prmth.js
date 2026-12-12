#!/usr/bin/env node
"use strict";

const { spawnSync } = require("child_process");
const fs = require("fs");
const path = require("path");

const isWin = process.platform === "win32";
const binName = isWin ? "prmth.exe" : "prmth";
const binPath = path.join(__dirname, "..", "native", binName);

if (!fs.existsSync(binPath)) {
  console.error(
    "[prmth] Native binary not found at " +
      binPath +
      "\nRun `npm rebuild prmth` or install via curl:\n" +
      "  curl -fsSL https://raw.githubusercontent.com/primathaa/PRIMATHA-CLI/main/install.sh | sh"
  );
  process.exit(1);
}

const res = spawnSync(binPath, process.argv.slice(2), {
  stdio: "inherit",
});

if (res.error) {
  console.error("[prmth] Failed to launch binary:", res.error.message);
  process.exit(1);
}

process.exit(res.status === null ? 1 : res.status);
