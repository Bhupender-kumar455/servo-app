# servo-app

A small test: [Servo](https://servo.org), a complete web engine written in Rust, inside an
[egui](https://github.com/emilk/egui) window. It shows web pages including their JavaScript.

All of it is in `src/main.rs`. Servo paints into a texture in egui's own OpenGL context, so nothing is
copied, and egui can draw on top of the page.

On Windows, [ANGLE](https://chromium.googlesource.com/angle/angle) turns OpenGL into Direct3D, as in
Servo's own browser, because Intel's OpenGL driver crashes on some of Servo's shaders. The folder
`glutin-winit` is a copy of the library of that name, with one line changed to prefer ANGLE.

## Building

GitHub builds it after every push (`.github/workflows/build.yml`), and the finished program is under
"Artifacts" in the build's summary. To build it on a Windows PC, you need the Visual Studio C++ tools,
LLVM, Python and Rust's MSVC toolchain. Then run `cargo build --release`.

## Using it

Start `servo-app.exe`, with an address if you like. It needs the files `libEGL.dll` and
`libGLESv2.dll` (ANGLE) next to it. Cookies and other data of websites go into the folder `data`.

What doesn't work yet: tabs, drop-down lists, right-click menus, choosing files, messages that pages
pop up, video and sound, and 3D graphics (WebGL).

## Licenses

Servo is under the [Mozilla Public License 2.0](https://github.com/servo/servo/blob/main/LICENSE), and
its source code is at <https://github.com/servo/servo>. The build uses version 0.9.0 unchanged. ANGLE is
under a [BSD license](https://chromium.googlesource.com/angle/angle/+/HEAD/LICENSE), and glutin-winit
under the MIT license in its folder.
