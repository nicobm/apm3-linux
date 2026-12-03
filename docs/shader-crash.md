# El shader CRT: el crash y el playfield negro

> Nota: cuando se escribió este documento el shader se activaba con **F7**.
> Hoy **F7 no hace nada** y el preset se aplica en la **vista 3 del carrusel de
> F8** (bezel → playfield → playfield + shader). El fix técnico es el mismo.

Este documento explica los **dos** bugs que tuvo el preset Slang (`crt-easymode`)
sobre el playfield y cómo quedaron arreglados:

1. el payload se caía a los pocos frames de activar el shader (refcount);
2. después de eso, el playfield quedaba **negro** y el modo **F8** con el bezel
   original del juego no dibujaba nada (estado de Direct3D pisado).

## Contexto

El payload (`wal_apm3.dll`, Rust) enlaza [librashader](https://github.com/SnowflakePowered/librashader)
(0.12.1, backend **Direct3D 9**). En la vista 3 de **F8** se activa el preset
CRT `crt-easymode` de libretro/slang-shaders y se aplica **solo sobre el
rectángulo del playfield**, nunca sobre los bezels ni las barras negras.

El flujo por frame es:

```
presente del juego (screenshot::present)
  └─> nobezel::compose          // playfield + back buffer
        └─> shader::render      // F7: librashader sobre el playfield
              └─> FilterChain::frame()   // renderiza el preset
```

`shader::render` crea una textura offscreen del tamaño del rectángulo del
playfield, deja que librashader dibuje ahí, y copia el resultado al back buffer
con `StretchRect`.

---

## Bug 1: crash a `0x0` (refcount de COM)

### Síntoma

El shader **compilaba y renderizaba el primer frame** (`apm3: shader loaded`,
`nobezel: playfield with shader` en el log), y a los pocos frames el juego se
caía con:

```
wine: Unhandled page fault on execute access to 00000000 at address 00000000
crash: access violation (reading 0x0) at 0x0
crash: eip=00000000 ...
```

El CPU saltaba a la dirección `0` (puntero a función nulo).

### Diagnóstico

Desensamblando el DLL (`i686-w64-mingw32-objdump`) y mapeando las direcciones
del volcado de crash con `nm`, el salto a `0` estaba en:

```asm
mov    (%eax),%ecx        ; ecx = vtable del objeto COM
call   *0x30(%ecx)        ; entrada 12 de la vtable
```

La entrada `12` de la vtable de un `IDirect3DSurface9` es **`GetDesc`**, y
valía `0`. El `GetDesc` era sobre la *surface offscreen* que el payload crea
para que librashader dibuje el playfield filtrado.

La surface había sido **liberada** (refcount 0) y el payload seguía usando un
puntero colgante.

### Causa raíz: `Release` en el `Drop` de windows-rs

En `shader::render` el payload recibe del juego punteros COM crudos
(`*mut c_void`) y los convertía con `transmute` a los wrappers de `windows-rs`:

```rust
let device:  IDirect3DDevice9  = unsafe { std::mem::transmute(device) };
let texture: IDirect3DTexture9 = unsafe { std::mem::transmute(texture) };
let surface: IDirect3DSurface9 = unsafe { std::mem::transmute(target.surface) };
```

Esos tipos son `#[repr(transparent)]`, pero implementan `Clone` → `AddRef()` y
**`Drop` → `Release()`**. Al terminar `render()`, los wrappers se dropeaban y
llamaban `Release()` sobre objetos que **no son del payload**:

- el device (refcount alto, no se notaba),
- la textura del playfield del juego,
- y la **surface offscreen** (la crítica).

Como `render()` corre una vez por frame, la surface perdía una referencia por
frame: al llegar a 0, DXVK la liberaba y el siguiente `GetDesc` leía la vtable
en `0`.

### El fix

El juego es el dueño de esos objetos; el payload solo los **toma prestados**
durante el frame. Se envuelven en
[`ManuallyDrop`](https://doc.rust-lang.org/std/mem/struct.ManuallyDrop.html)
para que su `Drop` no dispare `Release()`:

```rust
let device  = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DDevice9>(device) });
let texture = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DTexture9>(texture) });
let surface = ManuallyDrop::new(unsafe { std::mem::transmute::<P, IDirect3DSurface9>(target.surface) });
let viewport = Viewport { output: &*surface, /* ... */ };
```

`&*surface` (y `&device` / `&texture`) dan la referencia que librashader
necesita, sin liberar nada. La surface y la textura offscreen las libera el
propio payload en `release_target`, que sí es dueño de esas referencias.

---

## Bug 2: playfield negro y bezel de F8 invisible (state block anulado)

Con el crash arreglado, el shader cargaba y dibujaba, pero:

- el playfield se veía **negro** (o blanco con shaders de prueba), y
- al pasar con **F8** al tercer modo, el **bezel original del juego no
  aparecía**.

### Causa raíz

El runtime vendorizado `librashader-runtime-d3d9` tenía anulado el **state
block** de D3D9 en `src/deps/librashader-runtime-d3d9/src/graphics_pipeline.rs`:

```rust
pub struct D3D9State;

impl D3D9State {
    pub fn new(_device: &IDirect3DDevice9) -> error::Result<D3D9State> {
        Ok(D3D9State)
    }
}
```

Durante la depuración del crash de refcount se había dejado así. Con el state
block anulado, cada frame filtrado dejaba el device con **el estado de
librashader**:

- render target 0 apuntando a la textura offscreen,
- viewport del playfield filtrado,
- vertex/pixel shader de librashader,
- stream source y vertex declaration del quad,
- texturas y samplers,
- render states (cull, Z, color write, alpha blend),
- transforms (MVP).

El juego no resetea todo eso en cada frame. En el siguiente frame dibujaba el
playfield (o el bezel de F8) **hacia el render target equivocado y con los
shaders equivocados**, por eso el playfield quedaba negro y el bezel oficial no
aparecía.

### El fix

Se restauró el state block **upstream** en
`src/deps/librashader-runtime-d3d9/src/graphics_pipeline.rs`:

```rust
let block = device.CreateStateBlock(D3DSBT_ALL)?;
block.Capture()?;
// ... frame de librashader ...
// Drop: block.Apply()  -> restaura el estado del juego
```

librashader guarda el estado **antes** de tocar el device y lo restaura al
terminar el frame. Así el juego sigue dibujando con su render target,
viewport, shaders y texturas de siempre.

Esto es lo que arregló, a la vez:

- que el preset funcione desde el primer frame renderizado,
- que el playfield no quede negro después de usar el shader,
- que el primer modo del carrusel de **F8** vuelva a mostrar el bezel original.

---

## Cómo se verificó

- Con un shader que pinta **rojo fijo** se confirmó que el chain dibuja y que
  el `StretchRect` al back buffer funciona (el playfield se veía rojo).
- Con shaders que **muestrean** la textura (`copy`, `invert`, `center`) se
  aisló el problema de muestreo/estado: el target quedaba negro/blanco.
- Al restaurar el state block, el preset anduvo desde el primer frame y el
  modo bezel de F8 volvió a dibujar.
- Se quitó toda la instrumentación temporal (`WAL_APM3_SHADER_DEBUG`,
  `FORCE_COPY`, `COPY_INPUT`, `REDINPUT`, logs de HLSL/bindings y el clear
  magenta). Queda solo el fix.

Nota sobre los screenshots: el capturador del payload (`WAL_SCREENSHOT`) lee el
back buffer del device, que no siempre es el buffer que termina presentando el
juego cuando hay swap chains/overlay de por medio. Para validar el shader hay
que mirar la ventana en vivo; los BMP pueden mostrar el frame sin filtrar.

## Estado final del código

- `src/apm3/payload/crates/payload-apm3/src/shader.rs`:
  - `ManuallyDrop` para device/textura/surface prestados;
  - textura offscreen del tamaño del playfield + `StretchRect` al back buffer;
  - sin instrumentación de debug.
- `src/deps/librashader-runtime-d3d9`:
  - import de D3DX en `d3dx9_36` (Wine implementa ahí
    `D3DXGetShaderConstantTable`);
  - **state block de D3D9 restaurado** (`CreateStateBlock(D3DSBT_ALL)` +
    `Capture`/`Apply`), igual que upstream.
- `src/apm3/profiles/senxin-aleste.toml`:
  - `WAL_APM3_SHADER = "Z:/app/share/apm3/shaders/crt-easymode.slangp"`;
  - `WAL_APM3_NOBEZEL = "1"` para capturar el playfield; el juego arranca en el
    bezel original y F8 lleva al shader en la tercera vista.
- `io.github.nicobm.Apm3Linux.yml`:
  - módulo `apm3-shaders` con el preset `crt-easymode` inline en el manifest
    (GPL, by EasyMode; upstream `libretro/slang-shaders` commit
    `5abc83746610d90cced73d6fbe66538a2335fee1`).

## Cómo probarlo

El banco de pruebas acepta el preset y variables de entorno del sandbox:

```sh
python3 src/tools/apm3_playtest.py \
  --shader 'Z:/app/share/apm3/shaders/crt-easymode.slangp' \
  --display-start shader \
  --mode idle
```

- `--shader PATH`: `WAL_APM3_SHADER` para el test (no toca el perfil instalado).
- `--display-start shader`: `WAL_APM3_DISPLAY_START=shader`, arranca en la
  tercera vista del carrusel (playfield + CRT).
- `--env KEY=VALUE`: variables extra del sandbox (repetible).

Para cerrar el juego, **ESC** (el test lo espera; no hace falta matarlo).
