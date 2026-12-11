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
        // the import library maps the decorated symbols to the undecorated DLL
        // exports so the real D3DXGetShaderConstantTable is reached (Wine's @8
        // alias is a stub). build.py generates it with mingw dlltool; a plain
        // `cargo build` needs WAL_D3DX9_IMPORT_LIB pointing at the same file.
        let import = std::env::var("WAL_D3DX9_IMPORT_LIB").unwrap_or_default();
        let import = std::path::PathBuf::from(import);
        if !import.is_file() {
            panic!(
                "the 32-bit d3dx9_36 import library is missing: run build.py, or set \
                 WAL_D3DX9_IMPORT_LIB to the libwal_d3dx9_36.a it generates"
            );
        }
        let directory = import.parent().expect("import library without a parent");
        println!("cargo:rustc-link-search=native={}", directory.display());
        println!("cargo:rustc-link-lib=static=wal_d3dx9_36");
        println!("cargo:rerun-if-changed={}", import.display());
        println!("cargo:rustc-cdylib-link-arg={}", def.display());
        // the decorated .def names resolve Rust's undecorated exports of the same functions
        println!("cargo:rustc-cdylib-link-arg=-Wl,--enable-stdcall-fixup");
    }
}
