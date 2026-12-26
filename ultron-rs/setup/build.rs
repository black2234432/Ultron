//! Puts Ultron's files inside Ultron-Setup.exe: everything in the folder ULTRON_PACKAGE (ultron.exe and Microsoft's runtime
//! files). Without it (tests), the setup is empty and says so.
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=ULTRON_PACKAGE");
    let mut list = String::from("[\n");
    if let Some(dir) = std::env::var_os("ULTRON_PACKAGE") {
        let dir = std::fs::canonicalize(dir).expect("the folder ULTRON_PACKAGE");
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut files: Vec<_> = std::fs::read_dir(&dir).expect("reading ULTRON_PACKAGE").map(|f| f.unwrap().path()).filter(|p| p.is_file()).collect();
        files.sort();
        assert!(files.iter().any(|f| f.file_name().unwrap() == "ultron.exe"), "no ultron.exe in {}", dir.display());
        for f in files {
            println!("cargo:rerun-if-changed={}", f.display());
            list += &format!("    ({:?}, include_bytes!({:?}) as &[u8]),\n", f.file_name().unwrap().to_str().unwrap(), f.to_str().unwrap());
        }
        if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
            // his icon, sharp text, and no administrator's rights: he lives in the owner's own folders
            tauri_winres::WindowsResource::new().set_icon("../app/icons/icon.ico").set("ProductName", "Ultron").set("FileDescription", "Ultron Setup")
                .set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware></windowsSettings></application>
</assembly>"#)
                .compile().expect("the setup's icon");
        }
    }
    list += "]\n";
    std::fs::write(Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("files.rs"), list).unwrap();
}
