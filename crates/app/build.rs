//! On the Mac: builds the Swift shim. On Windows: gives the program its icon and version.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => shim(),
        Ok("windows") => resources(),
        _ => (),
    }
}

fn run(program: &str, arguments: &[&str]) -> String {
    let output = std::process::Command::new(program).args(arguments).output().unwrap_or_else(|e| panic!("{program}: {e}"));
    assert!(output.status.success(), "{program} failed:\n{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn shim() {
    println!("cargo:rerun-if-changed=shim/Shim.swift");
    let out = std::env::var("OUT_DIR").expect("cargo sets it");
    let sdk = run("xcrun", &["--sdk", "macosx", "--show-sdk-path"]);
    let library = format!("{out}/liboutloudshim.a");
    run("xcrun", &[
        "swiftc", "-emit-library", "-static", "-parse-as-library", "-O", "-swift-version", "6", "-module-name", "OutloudShim", "-sdk", &sdk,
        "-target", "arm64-apple-macos26.0", "-o", &library, "shim/Shim.swift",
    ]);
    let compiler = run("xcrun", &["--find", "swiftc"]);
    let toolchain = compiler.trim_end_matches("/bin/swiftc");
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo:rustc-link-search=native={toolchain}/lib/swift/macosx");
    println!("cargo:rustc-link-lib=static=outloudshim");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

fn resources() {
    println!("cargo:rerun-if-changed=assets/Outloud.ico");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon_with_id("assets/Outloud.ico", "1")
        .set("ProductName", "Outloud")
        .set("FileDescription", "Outloud")
        // Today's buttons and dialogs, not those of Windows 95.
        .set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>"#,
        );
    // Cross-compiled from a Mac, the tools have the target in their names.
    if std::env::var("HOST").is_ok_and(|h| !h.contains("windows")) {
        resource.set_windres_path("x86_64-w64-mingw32-windres").set_ar_path("x86_64-w64-mingw32-ar");
    }
    resource.compile().expect("the icon and version can be added");
}
