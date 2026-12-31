// Publica uma versão nova: testes, build, instalador assinado e release no GitHub.
//
//   node scripts/release.mjs notas.md       publica
//   node scripts/release.mjs --build-only   só gera os arquivos em dist\
//
// A versão vem do Cargo.toml. Os apps instalados leem o latest.json da última
// release e só aceitam o instalador se a assinatura bater com a chave pública
// que está em src/updates.rs.
//
// A chave privada fica em ~/.tauri/axios-temp-updater.key (ou em
// AXIOS_TEMP_KEY). Sem ela não há como atualizar quem já instalou: faça backup.

import { execFileSync, spawnSync } from "node:child_process";
import { createPrivateKey, createPublicKey, sign } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = "YuriTals/axios-temp";
const ROOT = fileURLToPath(new URL("..", import.meta.url));
const DIST = join(ROOT, "dist");

function fail(message) {
  console.error(`\n[release] ${message}`);
  process.exit(1);
}
const step = (message) => console.log(`\n[release] ${message}`);
const read = (cmd, args) => execFileSync(cmd, args, { cwd: ROOT, encoding: "utf8" }).trim();
function run(cmd, args) {
  if (spawnSync(cmd, args, { cwd: ROOT, stdio: "inherit" }).status !== 0) fail(`${cmd} falhou. Nada foi publicado.`);
}

function loadKey() {
  const path = process.env.AXIOS_TEMP_KEY || join(homedir(), ".tauri", "axios-temp-updater.key");
  if (!existsSync(path)) fail(`Chave privada não encontrada em ${path}.`);
  const key = createPrivateKey(readFileSync(path));
  const publicHex = createPublicKey(key).export({ type: "spki", format: "der" }).subarray(-32).toString("hex");
  if (!readFileSync(join(ROOT, "src/updates.rs"), "utf8").includes(publicHex)) {
    fail("A chave privada não corresponde à chave pública em src/updates.rs.");
  }
  return key;
}

function findMakensis() {
  const local = process.env.LOCALAPPDATA ?? "";
  const programs = process.env["ProgramFiles(x86)"] ?? "";
  const found = [join(local, "tauri/NSIS/makensis.exe"), join(programs, "NSIS/makensis.exe")].find(existsSync);
  return found ?? "makensis";
}

const [arg] = process.argv.slice(2);
const buildOnly = arg === "--build-only";
if (!buildOnly && (!arg || !existsSync(arg))) fail("Informe o arquivo de notas: node scripts/release.mjs notas.md");

const version = /^version = "(\d+\.\d+\.\d+)"/m.exec(readFileSync(join(ROOT, "Cargo.toml"), "utf8"))?.[1];
if (!version) fail("Não achei a versão no Cargo.toml.");
const tag = `v${version}`;
const key = loadKey();

if (!buildOnly) {
  step(`Conferindo git e versão (${tag})`);
  if (read("git", ["status", "--porcelain"])) fail("Há mudanças sem commit.");
  run("git", ["fetch", "-q", "origin"]);
  if (read("git", ["rev-parse", "HEAD"]) !== read("git", ["rev-parse", "origin/main"])) fail("O commit local não está no GitHub. Rode git push antes.");
  if (spawnSync("gh", ["release", "view", tag, "-R", REPO], { stdio: "ignore" }).status === 0) {
    fail(`A versão ${tag} já foi publicada. Aumente a versão no Cargo.toml.`);
  }
}

step("Testando e compilando");
run("cargo", ["test"]);
run("cargo", ["build", "--release"]);

step("Gerando o instalador");
mkdirSync(DIST, { recursive: true });
run(findMakensis(), ["/V2", "/INPUTCHARSET", "UTF8", `/DVERSION=${version}`, "installer\\installer.nsi"]);
const installer = join(DIST, `AxiosTemp-${version}-setup.exe`);

// A versão entra na assinatura: ninguém consegue passar um instalador antigo por novo.
const message = Buffer.concat([Buffer.from(`Axios Temp ${version}\n`), readFileSync(installer)]);
const manifest = join(DIST, "latest.json");
writeFileSync(manifest, JSON.stringify({ version, signature: sign(null, message, key).toString("hex") }, null, 2) + "\n");
console.log(`${installer}\n${manifest}`);

if (!buildOnly) {
  step("Publicando no GitHub");
  run("gh", ["release", "create", tag, installer, manifest, "-R", REPO, "--target", "main", "--title", `Axios Temp ${version}`, "--notes-file", arg, "--latest"]);
  console.log(`\n[release] ${tag} publicada. Os apps instalados vão oferecer a atualização.`);
}
