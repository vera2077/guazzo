//! Embed the Windows icon and version metadata in the executable.

fn main() {
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
            return;
        }
        let icon = std::path::Path::new("../../src-tauri/icons/icon.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        let mut res = winres::WindowsResource::new();
        res.set_icon(icon.to_string_lossy().as_ref());
        res.set("ProductName", "Guazzo");
        res.set("FileDescription", "Guazzo offline image editor");
        res.set("CompanyName", "Guazzo");
        res.set("LegalCopyright", "Apache-2.0");
        let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
        let mut parts = version.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        let major = parts.next().unwrap_or(0).min(0xffff);
        let minor = parts.next().unwrap_or(0).min(0xffff);
        let patch = parts.next().unwrap_or(0).min(0xffff);
        let revision = parts.next().unwrap_or(0).min(0xffff);
        let packed = (major << 48) | (minor << 32) | (patch << 16) | revision;
        res.set_version_info(winres::VersionInfo::FILEVERSION, packed);
        res.set_version_info(winres::VersionInfo::PRODUCTVERSION, packed);
        res.set_version_info(winres::VersionInfo::FILETYPE, 1);
        res.set("FileVersion", &version);
        res.set("ProductVersion", &version);
        if let Err(err) = res.compile() {
            println!("cargo:warning=failed to embed Windows resources: {err}");
        }
        // GNU ld drops archive members that define no referenced symbols, which
        // is exactly what a resource-only object looks like.
        if cfg!(target_env = "gnu") {
            println!("cargo:rustc-link-arg=-Wl,--whole-archive");
            println!("cargo:rustc-link-arg=-lresource");
            println!("cargo:rustc-link-arg=-Wl,--no-whole-archive");
        }
    }
}
