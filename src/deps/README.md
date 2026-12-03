# src/deps

Third-party code vendored into this repository, kept separate from our own
`src/apm3` and `src/wrapper` code.

## librashader-runtime-d3d9

`librashader-runtime-d3d9` 0.12.1 from
[crates.io](https://crates.io/crates/librashader-runtime-d3d9/0.12.1)
([SnowflakePowered/librashader](https://github.com/SnowflakePowered/librashader),
MPL-2.0 OR GPL-3.0-only). The payload links it to run the Slang CRT preset
(F7) on the game's Direct3D 9 device.

The payload workspace references it with a path patch in
`src/apm3/payload/Cargo.toml`:

```toml
[patch.crates-io]
librashader-runtime-d3d9 = { path = "../../deps/librashader-runtime-d3d9" }
```

Changes from the published 0.12.1 crate:

- the D3DX import is `D3DX9_36` instead of `D3DX9_43`: Wine implements
  `D3DXGetShaderConstantTable` in the former, not in its `d3dx9_43` stub;
- the D3D9 state block (`CreateStateBlock(D3DSBT_ALL)` + `Capture`/`Apply`
  around each filtered frame) is the upstream implementation, restored after
  an earlier debugging build had disabled it.

See [`../../docs/shader-crash.md`](../../docs/shader-crash.md) for the two
bugs (the COM refcount crash and the state-block black screen) and the fix.
The upstream license text is in `librashader-runtime-d3d9/` and the repository
license summary is in `LICENSE.md`.
