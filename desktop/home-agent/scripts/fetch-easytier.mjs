#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const EASYTIER_VERSION = "v2.6.4";
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PROJECT_ROOT = path.resolve(__dirname, "..");
const DEST_DIR = path.join(PROJECT_ROOT, "src-tauri", "resources", "easytier");
const MARKER_FILE = path.join(DEST_DIR, ".target");

const TARGET_ASSETS = {
  "aarch64-apple-darwin": {
    zip: `easytier-macos-aarch64-${EASYTIER_VERSION}.zip`,
    folder: "easytier-macos-aarch64",
    files: ["easytier-core", "easytier-cli"],
    isWindows: false,
    isMac: true,
  },
  "x86_64-apple-darwin": {
    zip: `easytier-macos-x86_64-${EASYTIER_VERSION}.zip`,
    folder: "easytier-macos-x86_64",
    files: ["easytier-core", "easytier-cli"],
    isWindows: false,
    isMac: true,
  },
  "x86_64-pc-windows-msvc": {
    zip: `easytier-windows-x86_64-${EASYTIER_VERSION}.zip`,
    folder: "easytier-windows-x86_64",
    files: ["easytier-core.exe", "easytier-cli.exe", "wintun.dll"],
    optional: ["Packet.dll"],
    isWindows: true,
    isMac: false,
  },
  "aarch64-pc-windows-msvc": {
    zip: `easytier-windows-arm64-${EASYTIER_VERSION}.zip`,
    folder: "easytier-windows-arm64",
    files: ["easytier-core.exe", "easytier-cli.exe", "wintun.dll"],
    optional: ["Packet.dll"],
    isWindows: true,
    isMac: false,
  },
};

function detectHostTarget() {
  const plat = process.platform;
  const arch = process.arch;
  if (plat === "darwin" && arch === "arm64") return "aarch64-apple-darwin";
  if (plat === "darwin" && arch === "x64") return "x86_64-apple-darwin";
  if (plat === "win32" && arch === "x64") return "x86_64-pc-windows-msvc";
  if (plat === "win32" && arch === "arm64") return "aarch64-pc-windows-msvc";
  throw new Error(`Unsupported host platform/arch: ${plat}/${arch}. Pass --target explicitly.`);
}

function parseArgs(argv) {
  let target = "";
  let force = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--force") force = true;
    else if (a === "--target" && i + 1 < argv.length) target = argv[++i];
    else if (a.startsWith("--target=")) target = a.slice("--target=".length);
  }
  return { target: target || detectHostTarget(), force };
}

function findFileRecursive(rootDir, fileName) {
  const entries = fs.readdirSync(rootDir, { withFileTypes: true });
  for (const e of entries) {
    const full = path.join(rootDir, e.name);
    if (e.isFile() && e.name.toLowerCase() === fileName.toLowerCase()) return full;
    if (e.isDirectory()) {
      const hit = findFileRecursive(full, fileName);
      if (hit) return hit;
    }
  }
  return null;
}

async function downloadFile(url, outPath) {
  console.log(`Downloading ${url} ...`);
  if (process.platform !== "win32") {
    execFileSync(
      "curl",
      ["-fSL", "--retry", "3", "--connect-timeout", "20", "--max-time", "300", "-o", outPath, url],
      { stdio: "inherit" },
    );
    const stat = fs.statSync(outPath);
    console.log(`Downloaded ${(stat.size / (1024 * 1024)).toFixed(2)} MiB`);
    return;
  }
  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) {
    throw new Error(`Download failed: HTTP ${res.status} ${res.statusText} for ${url}`);
  }
  const buf = Buffer.from(await res.arrayBuffer());
  fs.writeFileSync(outPath, buf);
  console.log(`Downloaded ${(buf.length / (1024 * 1024)).toFixed(2)} MiB`);
}

function extractZip(zipPath, outDir, isWindows) {
  if (isWindows) {
    execFileSync(
      "powershell.exe",
      [
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        `Expand-Archive -LiteralPath '${zipPath.replace(/'/g, "''")}' -DestinationPath '${outDir.replace(/'/g, "''")}' -Force`,
      ],
      { stdio: "inherit" },
    );
  } else {
    execFileSync("unzip", ["-q", "-o", zipPath, "-d", outDir], { stdio: "inherit" });
  }
}

async function main() {
  const { target, force } = parseArgs(process.argv.slice(2));
  const spec = TARGET_ASSETS[target];
  if (!spec) {
    throw new Error(`Unknown target: ${target}. Supported: ${Object.keys(TARGET_ASSETS).join(", ")}`);
  }

  fs.mkdirSync(DEST_DIR, { recursive: true });
  const expectedMarker = `${EASYTIER_VERSION}:${target}`;
  if (!force && fs.existsSync(MARKER_FILE)) {
    const current = fs.readFileSync(MARKER_FILE, "utf8").trim();
    const allPresent = spec.files.every((f) => fs.existsSync(path.join(DEST_DIR, f)));
    if (current === expectedMarker && allPresent) {
      console.log(`EasyTier ${expectedMarker} already cached in ${DEST_DIR}`);
      return;
    }
  }

  // Clean previous target files so we never mix architectures.
  for (const name of fs.readdirSync(DEST_DIR)) {
    if (name === ".gitkeep") continue;
    fs.rmSync(path.join(DEST_DIR, name), { recursive: true, force: true });
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "easytier-fetch-"));
  try {
    const zipPath = path.join(tmpDir, spec.zip);
    const extractDir = path.join(tmpDir, "extract");
    fs.mkdirSync(extractDir, { recursive: true });
    const url = `https://github.com/EasyTier/EasyTier/releases/download/${EASYTIER_VERSION}/${spec.zip}`;
    await downloadFile(url, zipPath);
    extractZip(zipPath, extractDir, process.platform === "win32");

    for (const fileName of spec.files) {
      const src = findFileRecursive(extractDir, fileName);
      if (!src) throw new Error(`Required file '${fileName}' not found inside ${spec.zip}`);
      const dst = path.join(DEST_DIR, fileName);
      fs.copyFileSync(src, dst);
      if (!spec.isWindows) fs.chmodSync(dst, 0o755);
      console.log(`Staged ${fileName}`);
    }
    for (const optName of spec.optional || []) {
      const src = findFileRecursive(extractDir, optName);
      if (src) {
        fs.copyFileSync(src, path.join(DEST_DIR, optName));
        console.log(`Staged optional ${optName}`);
      }
    }

    if (spec.isMac && process.platform === "darwin") {
      for (const fileName of spec.files) {
        const dst = path.join(DEST_DIR, fileName);
        execFileSync("codesign", ["--force", "--sign", "-", dst], { stdio: "inherit" });
      }
      console.log("Ad-hoc codesigned macOS EasyTier binaries.");
    }

    fs.writeFileSync(MARKER_FILE, `${expectedMarker}\n`, "utf8");
    console.log(`Ready: ${expectedMarker}`);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
