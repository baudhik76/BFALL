use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=packaging/BFALL.rc");
    println!("cargo:rerun-if-changed=packaging/BFALL.ico");

    if !cfg!(windows) || std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let sdk = PathBuf::from(std::env::var_os("ProgramFiles(x86)").expect("ProgramFiles(x86)"))
        .join("Windows Kits")
        .join("10")
        .join("bin");
    let compiler = std::fs::read_dir(sdk)
        .expect("install the Windows SDK with the MSVC build tools")
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version: Vec<u32> = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let compiler = entry.path().join("x64").join("rc.exe");
            compiler.is_file().then_some((version, compiler))
        })
        .max_by(|left, right| left.0.cmp(&right.0))
        .expect("Windows SDK resource compiler (x64)")
        .1;

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let version = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        "0",
    ];
    std::fs::write(
        out.join("version.h"),
        format!(
            "#define BFALL_VERSION {}\n#define BFALL_VERSION_STRING \"{}\"\n",
            version.join(","),
            version.join(".")
        ),
    )
    .expect("write the BFALL resource version");
    for (binary, desktop) in [("bfall", "0"), ("bfall-desktop", "1")] {
        let resource = out.join(format!("{binary}.res"));
        let status = Command::new(&compiler)
            .current_dir("packaging")
            .args(["/nologo", "/d"])
            .arg(format!("BFALL_DESKTOP={desktop}"))
            .arg("/i")
            .arg(&out)
            .arg("/fo")
            .arg(&resource)
            .arg("BFALL.rc")
            .status()
            .expect("start the Windows SDK resource compiler");
        assert!(status.success(), "compile {binary} resources");
        println!("cargo:rustc-link-arg-bin={binary}={}", resource.display());
    }
}
