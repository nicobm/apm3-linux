# Por qué crasheaba el shader CRT (F7)

Este documento explica el bug que hacía que el payload se cayera a los pocos
frames de activar el shader Slang (`crt-easymode`) sobre el playfield, y el fix.

## Contexto

El payload (`wal_apm3.dll`, Rust) enlaza [librashader](https://github.com/SnowflakePowered/librashader)
(0.12.1, backend **Direct3D 9**). Con **F7** se activa el preset CRT
`crt-easymode` de libretro/slang-shaders y se aplica **solo sobre el
rectángulo del playfield**, nunca sobre los bezels, las barras negras ni la
leyenda de controles.

El flujo por frame es:

```
presente del juego (screenshot::present)
  └─> nobezel::compose          // playfield + back buffer
        └─> shader::render      // F7: librashader sobre el playfield
              └─> FilterChain::frame()   // renderiza el preset
```

## Síntoma

El shader **compilaba y renderizaba el primer frame** correctamente
(`apm3: shader loaded`, `nobezel: playfield with shader` en el log), y luego
el juego se caía con:

```
wine: Unhandled page fault on execute access to 00000000 at address 00000000
crash: access violation (reading 0x0) at 0x0
crash: eip=00000000 ...
```

Es decir, el CPU saltaba a la dirección `0` (un puntero a función nulo).

## Diagnóstico

Desensamblando el DLL (`i686-w64-mingw32-objdump`) y mapeando las direcciones
del volcado de crash con `nm`, el salto a `0` estaba en:

```asm
mov    (%eax),%ecx        ; ecx = vtable del objeto COM
call   *0x30(%ecx)        ; llama a la entrada 12 de la vtable
```

La entrada `12` de la vtable de un `IDirect3DSurface9` es **`GetDesc`**, y
valía **0**. El `GetDesc` era sobre la *surface offscreen* que el payload crea
para que librashader dibuje el playfield filtrado (luego la copia al back
buffer con `StretchRect`).

La vtable de la surface no se rompe sola: la surface había sido **liberada**
(refcount 0) y el payload seguía usando un puntero colgante.

## Causa raíz: `Release` en el `Drop` de los wrappers de windows-rs

En `shader::render` el payload recibe del juego punteros COM crudos
(`*mut c_void`) y los convertía con `transmute` a los wrappers de `windows-rs`:

```rust
let device:  IDirect3DDevice9   = unsafe { std::mem::transmute(device) };
let texture: IDirect3DTexture9  = unsafe { std::mem::transmute(texture) };
// ...
let surface: IDirect3DSurface9  = unsafe { std::mem::transmute(target.surface) };
```

Estos tipos de `windows-core` son `#[repr(transparent)]` sobre el puntero, pero
implementan `Clone` → `AddRef()` y **`Drop` → `Release()`**. Al terminar
`render()`, los tres wrappers se dropean y **llaman `Release()` sobre objetos
que no son suyos**:

- el device (refcount alto, no se nota),
- la textura del playfield del juego, y
- la **surface offscreen** (la crítica).

Como `render()` corre **una vez por frame**, la surface offscreen pierde una
referencia por frame:

```
frame 1: refcount 2 → (drop del wrapper) → 1
frame 2: refcount 1 → (drop del wrapper) → 0  → DXVK la libera
frame 3: target.surface es un puntero colgante → GetDesc → vtable nula → crash
```

La surface se creaba una sola vez y se reutilizaba; al quedar liberada, el
siguiente `GetDesc` leía memoria liberada (vtable en `0`) y el CPU saltaba a
`0`.

## El fix

El juego es el dueño de esos objetos; el payload solo los está **tomando
prestados** durante el frame. Se envolvieron los wrappers en
[`ManuallyDrop`](https://doc.rust-lang.org/std/mem/struct.ManuallyDrop.html)
para que su `Drop` no los libere:

```rust
let device  = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DDevice9>(device) });
let texture = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DTexture9>(texture) });
// ...
let surface = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DSurface9>(target.surface) });
let viewport = Viewport { /* ... */ output: &*surface, /* ... */ };
```

`&*surface` (y `&device` / `&texture`) dan el `&IDirect3DSurface9` que
librashader necesita, sin que el `Drop` del wrapper dispare un `Release()`.

La liberación correcta de la surface/texture offscreen ya la hace el código de
reset del payload (`release_target`, por el slot 2 de la vtable = `Release`),
que sí es dueño de esas referencias.

## Nota pendiente

`vendor/librashader-runtime-d3d9/src/graphics_pipeline.rs` anuló el *state
block* de D3D9 (`CreateStateBlock(D3DSBT_ALL)` + `Capture()`/`Apply()`),
durante la depuración de este crash. Eso no era la causa (el crash era el
refcount), pero deja el estado del device sin restaurar tras cada frame de
librashader (render target, shaders, sampler states). Conviene restaurarlo para
que el filtro no perturbe el render del juego.
