fn main() {
    #[cfg(target_os = "windows")]
    {
        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let assets_dir = manifest_dir
            .parent()
            .expect("crates dir")
            .join("pc-agent")
            .join("assets");
        let rc_file = assets_dir.join("app.rc");
        let ico_file = assets_dir.join("app.ico");

        println!("cargo:rerun-if-changed={}", rc_file.display());
        println!("cargo:rerun-if-changed={}", ico_file.display());

        if let Some(rc_exe) = find_rc_exe() {
            let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
            let res_out = out_dir.join("pc_client_app.res");
            let status = std::process::Command::new(rc_exe)
                .current_dir(&assets_dir)
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_out)
                .arg("app.rc")
                .status();
            match status {
                Ok(s) if s.success() && res_out.exists() => {
                    println!("cargo:rustc-link-arg-bins={}", res_out.display());
                }
                Ok(s) => println!("cargo:warning=rc.exe exited with {s}, app.ico not embedded"),
                Err(e) => println!("cargo:warning=failed to run rc.exe: {e}"),
            }
        } else {
            println!("cargo:warning=rc.exe not found, app.ico not embedded");
        }
    }
}

#[cfg(target_os = "windows")]
fn find_rc_exe() -> Option<std::path::PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let kits = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits) {
        let mut versions: Vec<std::path::PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for ver in versions {
            let cand = ver.join("x64").join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}
