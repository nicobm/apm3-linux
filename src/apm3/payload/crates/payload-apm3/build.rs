fn main() {
    // Pin the export ordinals of the original apm_x86.dll (see apm_x86.def); the 64-bit apm.dll
    // exports the same names undecorated: Rust's own exports.
    let def = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("apm_x86.def");
    println!("cargo:rerun-if-changed={}", def.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // librashader's glslang/SPIRV-Cross are C++: link their runtime into the
        // DLL, or the game needs libstdc++-6.dll/libgcc beside it.
        println!("cargo:rustc-cdylib-link-arg=-static-libstdc++");
        println!("cargo:rustc-cdylib-link-arg=-static-libgcc");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86")
    {
        // The 32-bit D3DX9 exports are stdcall-decorated in Wine's import stubs;
        // map the decorated symbols to the undecorated DLL exports so the real
        // D3DXGetShaderConstantTable is reached (Wine's @8 alias is a stub).
        let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let d3dx_def = out.join("d3dx9_36.def");
        std::fs::write(
            &d3dx_def,
            "LIBRARY d3dx9_36.dll\nEXPORTS\n\
             D3DXGetShaderVersion@4 = D3DXGetShaderVersion\n\
             D3DXGetShaderSize@4 = D3DXGetShaderSize\n\
             D3DXGetShaderConstantTable@8 = D3DXGetShaderConstantTable\n\
             D3DXCompileShader@40 = D3DXCompileShader\n",
        )
        .unwrap();
        let import = out.join("libd3dx9_36.a");
        let dlltool = std::env::var("DLLTOOL")
            .unwrap_or_else(|_| "i686-w64-mingw32-dlltool".to_string());
        let status = std::process::Command::new(&dlltool)
            .args(["-k", "-d"])
            .arg(&d3dx_def)
            .arg("-l")
            .arg(&import)
            .status()
            .unwrap_or_else(|error| panic!("cannot run {dlltool}: {error}"));
        assert!(status.success(), "{dlltool} failed");
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rerun-if-changed={}", d3dx_def.display());
        println!("cargo:rustc-cdylib-link-arg={}", def.display());
        // the decorated .def names resolve Rust's undecorated exports of the same functions
        println!("cargo:rustc-cdylib-link-arg=-Wl,--enable-stdcall-fixup");
    }
}
