//! Gives voxden.exe its icon, and the program the licenses of the libraries in it.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=../../assets/logo.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("../../assets/logo.ico")
            .compile()
            .expect("cannot embed the icon");
    }

    // The build scripts write the list with release/licenses.py; other builds do without.
    println!("cargo:rerun-if-env-changed=VOXDEN_LICENSES");
    let text = match env::var("VOXDEN_LICENSES") {
        Ok(path) => {
            println!("cargo:rerun-if-changed={path}");
            fs::read_to_string(&path).expect("cannot read VOXDEN_LICENSES")
        }
        Err(_) => "This build comes without the list of its libraries.\n".into(),
    };
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("third-party.txt"), text).expect("cannot write the licenses");
}
