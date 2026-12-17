//! Gives the program on Windows its icon, its name as Windows shows it in
//! Startup and Task Manager, and a manifest. The manifest asks for the
//! present look of dialogs, which lets their buttons have other text.

use std::env;
use std::io;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0" processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=../assets/gage.ico");
    println!("cargo:rerun-if-changed=build.rs");
    // The compiler of resources is there only on Windows.
    if !cfg!(windows) || env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    winresource::WindowsResource::new()
        .set_icon("../assets/gage.ico")
        .set("ProductName", "Gage Connect")
        .set("FileDescription", "Gage Connect")
        .set("CompanyName", "Gage")
        .set("OriginalFilename", "gage-tray.exe")
        .set_manifest(MANIFEST)
        .compile()
}
