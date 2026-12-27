use std::{env,path::PathBuf,process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/heart.res");
    if env::var("CARGO_CFG_TARGET_OS").as_deref()!=Ok("windows") {return}
    let resource=PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets/icons/heart.res");
    let file=if env::var("CARGO_CFG_TARGET_ENV").as_deref()==Ok("msvc") {
        resource
    } else {
        let out=PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("heart.o");
        let tool=env::var("WINDRES").unwrap_or_else(|_|if cfg!(windows){"windres".into()}else{"x86_64-w64-mingw32-windres".into()});
        let status=Command::new(tool).args(["-J","res","-O","coff","-i"]).arg(resource).arg("-o").arg(&out).status().expect("windres");
        assert!(status.success(),"Could not link the NWB icon");
        out
    };
    println!("cargo:rustc-link-arg-bin=nwb-video={}",file.display());
}
