# servo-app

A small test: [Servo](https://servo.org), a complete web engine written in Rust, inside an
[egui](https://github.com/emilk/egui) window. It shows web pages including their JavaScript.

All of it is in `src/main.rs`. Servo paints into a texture in egui's own OpenGL context, so nothing is
copied, and egui can draw on top of the page.

## Building

GitHub builds it after every push (`.github/workflows/build.yml`), and the finished program is under
"Artifacts" in the build's summary. To build it on a Windows PC, you need the Visual Studio C++ tools,
LLVM, Python and Rust's MSVC toolchain. Then run `cargo build --release`.

## Using it

Start `servo-app.exe`, with an address if you like. Cookies and other data of websites go into the
folder `data` next to it.

What doesn't work yet: tabs, drop-down lists, right-click menus, choosing files, messages that pages
pop up, video and sound, and 3D graphics (WebGL).

## Licenses

Servo is under the [Mozilla Public License 2.0](https://github.com/servo/servo/blob/main/LICENSE), and
its source code is at <https://github.com/servo/servo>. The build uses version 0.9.0 unchanged.
