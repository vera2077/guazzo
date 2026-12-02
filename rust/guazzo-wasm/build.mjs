import { execFileSync } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL(".", import.meta.url));
const workspace = fileURLToPath(new URL("..", import.meta.url));
rmSync(`${root}/pkg`, { recursive: true, force: true });
rmSync(`${root}/pkg-web`, { recursive: true, force: true });
execFileSync("cargo", ["build", "-p", "guazzo-wasm", "--target", "wasm32-unknown-unknown", "--release"], { stdio: "inherit", cwd: root });
mkdirSync(`${root}/pkg`, { recursive: true });
execFileSync("wasm-bindgen", ["--target", "nodejs", "--out-dir", `${root}/pkg`, `${workspace}/target/wasm32-unknown-unknown/release/guazzo_wasm.wasm`], { stdio: "inherit", cwd: root });
mkdirSync(`${root}/pkg-web`, { recursive: true });
execFileSync("wasm-bindgen", ["--target", "web", "--out-dir", `${root}/pkg-web`, `${workspace}/target/wasm32-unknown-unknown/release/guazzo_wasm.wasm`], { stdio: "inherit", cwd: root });
