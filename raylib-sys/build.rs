/* raylib-sys
   build.rs - Cargo build script

Copyright (c) 2018-2019 Paul Clement (@deltaphc)

This software is provided "as-is", without any express or implied warranty. In no event will the authors be held liable for any damages arising from the use of this software.

Permission is granted to anyone to use this software for any purpose, including commercial applications, and to alter it and redistribute it freely, subject to the following restrictions:

  1. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software in a product, an acknowledgment in the product documentation would be appreciated but is not required.

  2. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.

  3. This notice may not be removed or altered from any source distribution.
*/
#![allow(dead_code)]

extern crate bindgen;

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};

/// latest version on github's release page as of time or writing
const LATEST_RAYLIB_VERSION: &str = "5.0.0";
const LATEST_RAYLIB_API_VERSION: &str = "5";

#[derive(Debug)]
struct IgnoreMacros(HashSet<String>);

impl bindgen::callbacks::ParseCallbacks for IgnoreMacros {
    fn will_parse_macro(&self, name: &str) -> bindgen::callbacks::MacroParsingBehavior {
        if self.0.contains(name) {
            bindgen::callbacks::MacroParsingBehavior::Ignore
        } else {
            bindgen::callbacks::MacroParsingBehavior::Default
        }
    }
}
#[cfg(feature = "nobuild")]
fn build_with_cmake(_src_path: &str) {}

#[cfg(not(feature = "nobuild"))]
fn build_with_cmake(src_path: &str) {
    // CMake uses different lib directories on different systems.
    // I do not know how CMake determines what directory to use,
    // so we will check a few possibilities and use whichever is present.
    fn join_cmake_lib_directory(path: PathBuf) -> PathBuf {
        let possible_cmake_lib_directories = ["lib", "lib64", "lib32"];
        for lib_directory in &possible_cmake_lib_directories {
            let lib_path = path.join(lib_directory);
            if lib_path.exists() {
                return lib_path;
            }
        }
        path
    }

    let target = env::var("TARGET").expect("Cargo build scripts always have TARGET");

    let (platform, platform_os) = platform_from_target(&target);
    configure_windows_cmake_generator();
    configure_windows_emscripten_wrappers(&target);

    let mut conf = cmake::Config::new(src_path);
    let mut builder;
    let profile;
    #[cfg(debug_assertions)]
    {
        builder = conf.profile("Debug");
        builder = builder.define("CMAKE_BUILD_TYPE", "Debug");
        profile = "Debug";
    }

    #[cfg(not(debug_assertions))]
    {
        builder = conf.profile("Release");
        builder = builder.define("CMAKE_BUILD_TYPE", "Release");
        profile = "Release";
    }

    builder
        .define("BUILD_EXAMPLES", "OFF")
        .define("CMAKE_BUILD_TYPE", profile);

    // Keep the C build's macOS deployment target aligned with Rust's link
    // target to avoid version-mismatch warnings and linkage issues on newer
    // SDKs (e.g. GitHub macOS runners).
    if platform_os == PlatformOS::OSX {
        if let Ok(ver) = env::var("MACOSX_DEPLOYMENT_TARGET") {
            builder.define("CMAKE_OSX_DEPLOYMENT_TARGET", ver);
        }
    }

    // On Windows, cc-rs represents emsdk's batch-file compilers as
    // `cmd /c emcc.bat`. The cmake crate appends those wrapper args to
    // CMAKE_C_FLAGS, which makes clang see `/c` and `emcc.bat` as input
    // files. Defining the flags here keeps raylib's CMake build on the
    // emscripten toolchain without leaking Windows shell wrapper details.
    if platform == Platform::Web && cfg!(windows) {
        let cflags = emscripten_cmake_flags();
        builder
            .define("CMAKE_C_FLAGS", &cflags)
            .define("CMAKE_CXX_FLAGS", &cflags)
            .define("CMAKE_ASM_FLAGS", &cflags);
    }

    // Enable raylib's `SUPPORT_CUSTOM_FRAME_CONTROL` so the user drives
    // `SwapScreenBuffer`, `PollInputEvents`, and frame timing manually.
    //
    // Same reasoning as `noscreenshot`: pre-define the macro on the C compile
    // line via `cflag` rather than going through CMake's `CUSTOMIZE_BUILD`
    // switch. `CUSTOMIZE_BUILD=ON` defines `EXTERNAL_CONFIG_FLAGS`, which
    // makes raylib's `config.h` skip every other `SUPPORT_*` default and
    // breaks rendering (issue #40). Pre-defining the single macro lets
    // `config.h`'s `#ifndef` guard short-circuit while everything else flows
    // through normally. Before this fix the feature compiled but had no
    // effect, since `builder.define` only reaches the compiler under
    // `CUSTOMIZE_BUILD`.
    #[cfg(feature = "custom_frame_control")]
    builder.cflag("-DSUPPORT_CUSTOM_FRAME_CONTROL=1");

    // Enable wayland cmake flag if feature is specified. raylib 6.0 renamed
    // the knob from USE_WAYLAND (gone) to GLFW_BUILD_WAYLAND.
    #[cfg(feature = "wayland")]
    {
        builder.define("GLFW_BUILD_WAYLAND", "ON");
        builder.define("USE_EXTERNAL_GLFW", "ON"); // Necessary for wayland support in my testing
    }

    // Scope implementing flags for forcing OpenGL version
    // See all possible flags at https://github.com/raysan5/raylib/wiki/CMake-Build-Options
    {
        #[cfg(feature = "opengl_33")]
        builder.define("OPENGL_VERSION", "3.3");

        #[cfg(feature = "opengl_21")]
        builder.define("OPENGL_VERSION", "2.1");

        // #[cfg(feature = "opengl_11")]
        // builder.define("OPENGL_VERSION", "1.1");

        #[cfg(feature = "opengl_es_20")]
        {
            builder.define("OPENGL_VERSION", "ES 2.0");
            println!("cargo:rustc-link-lib=GLESv2");
            println!("cargo:rustc-link-lib=GLdispatch");
        }

        #[cfg(feature = "opengl_es_30")]
        {
            builder.define("OPENGL_VERSION", "ES 3.0");
            println!("cargo:rustc-link-lib=GLESv2");
            println!("cargo:rustc-link-lib=GLdispatch");
        }

        // raylib 6.0 CPU rasterizer (rlsw). Also implicitly enabled by
        // PLATFORM=Memory; we don't need to set it here in that case
        // because raylib's CMake flips OPENGL_VERSION=Software itself.
        #[cfg(all(feature = "software_render", not(feature = "platform_memory")))]
        builder.define("OPENGL_VERSION", "Software");

        // Once again felt this was necessary incase a default was changed :)
        #[cfg(not(any(
            feature = "opengl_33",
            feature = "opengl_21",
            // feature = "opengl_11",
            feature = "opengl_es_20",
            feature = "opengl_es_30",
            feature = "software_render",
            feature = "platform_memory"
        )))]
        builder.define("OPENGL_VERSION", "OFF");
    }

    // Disable raylib's built-in F12-screenshot keybind.
    //
    // raylib's `config.h` guards `SUPPORT_SCREEN_CAPTURE` behind
    // `#ifndef SUPPORT_SCREEN_CAPTURE / #define ... 1`, and the F12 handler in
    // rcore.c gates on `#if SUPPORT_SCREEN_CAPTURE`. Predefining the macro to
    // 0 on the C command line short-circuits the `#ifndef`, leaves it at 0,
    // and skips the handler.
    //
    // Why not the `CUSTOMIZE_BUILD=ON` route raylib's CMake exposes? That
    // switch also defines `EXTERNAL_CONFIG_FLAGS`, which makes `config.h`
    // skip its entire defaults block; every `SUPPORT_*` becomes undefined.
    // Rendering, the rtextures module, and Wayland window mapping all break
    // (issue #40). Going through `cflag` keeps every other default intact.
    #[cfg(feature = "noscreenshot")]
    builder.cflag("-DSUPPORT_SCREEN_CAPTURE=0");

    match platform {
        Platform::Desktop => {
            // `platform_memory` wins over everything else on desktop —
            // it's a full backend swap (no window, framebuffer in RAM).
            #[cfg(feature = "platform_memory")]
            {
                conf.define("PLATFORM", "Memory")
            }
            #[cfg(all(feature = "sdl", not(feature = "platform_memory")))]
            {
                // We link SDL after the build by reading raylib's own
                // resolved choice from the generated config file. See
                // emit_sdl_link_lib().
                conf.define("PLATFORM", "SDL")
            }
            #[cfg(not(any(feature = "sdl", feature = "platform_memory")))]
            {
                conf.define("PLATFORM", "Desktop")
            }
        }
        Platform::Web => {
            #[cfg(feature = "platform_web_rgfw")]
            {
                conf.define("PLATFORM", "WebRGFW")
            }
            #[cfg(not(feature = "platform_web_rgfw"))]
            {
                conf.define("PLATFORM", "Web")
            }
        }
        Platform::RPI => conf.define("PLATFORM", "Raspberry Pi"),
        Platform::Android => {
            // get required env variables
            let android_ndk_home = env::var("ANDROID_NDK_HOME")
                .expect("Please set the environment variable: ANDROID_NDK_HOME:(e.g /home/u/Android/Sdk/ndk/VXXX/)");
            let android_platform = target.split("-").last().expect("fail to parse the android version of the target triple, example:'aarch64-linux-android25'");
            let abi_version = android_platform
                .split("-")
                .last()
                .expect("Could not get abi version. Is ANDROID_PLATFORM valid?");
            let toolchain_file =
                format!("{}/build/cmake/android.toolchain.cmake", android_ndk_home);
            // Detect ANDROID_ABI using the target triple
            let android_arch_abi = match target.as_str() {
                "aarch64-linux-android" => "arm64-v8a",
                "armv7-linux-androideabi" => "armeabi-v7a",
                _ => panic!("Unsupported target triple for Android"),
            };
            // we'll set as many variables as possible according to:
            // https://developer.android.com/ndk/guides/cmake#command-line_1
            // https://cmake.org/cmake/help/v3.31/manual/cmake-toolchains.7.html#cross-compiling-for-android-with-the-ndk
            // how to build:
            // 0) set the correct linker in your game project's Cargo.toml (note: platform number should match):
            // [target.aarch64-linux-android]
            // linker = "/home/u/Android/Sdk/ndk/28.0.12433566/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android<PLATFORM_NUMBER>-clang"

            // 1) set env variable ANDROID_NDK_HOME
            // 2) compile with: `cargo ndk -t <ARCH> -p <PLATFORM_NUMBER> -o ./jniLibs build`
            // example(cargo ndk -t arm64-v8a -p 25 -o ./jniLibs build)

            conf.define("CMAKE_SYSTEM_NAME", "Android")
                .define("PLATFORM", "Android")
                .define("CMAKE_SYSTEM_VERSION", abi_version)
                .define("ANDROID_ABI", android_arch_abi)
                .define("CMAKE_ANDROID_ARCH_ABI", android_arch_abi)
                .define("CMAKE_ANDROID_NDK", &android_ndk_home)
                .define("ANDROID_PLATFORM", android_platform)
                .define("CMAKE_TOOLCHAIN_FILE", &toolchain_file)
        }
    };

    let dst = conf.build();
    let dst_lib = join_cmake_lib_directory(dst);
    #[cfg(all(feature = "sdl", not(feature = "platform_memory")))]
    if platform == Platform::Desktop {
        emit_sdl_link_lib(&dst_lib);
    }
    // on windows copy the static library to the proper file name
    if platform_os == PlatformOS::Windows {
        if Path::new(&dst_lib.join("raylib.lib")).exists() {
            // DO NOTHING
        } else if Path::new(&dst_lib.join("raylib_static.lib")).exists() {
            std::fs::copy(
                dst_lib.join("raylib_static.lib"),
                dst_lib.join("raylib.lib"),
            )
            .expect("failed to create windows library");
        } else if Path::new(&dst_lib.join("libraylib_static.a")).exists() {
            std::fs::copy(
                dst_lib.join("libraylib_static.a"),
                dst_lib.join("libraylib.a"),
            )
            .expect("failed to create windows library");
        } else if Path::new(&dst_lib.join("libraylib.a")).exists() {
            // DO NOTHING
        } else {
            panic!("failed to create windows library");
        }
    } // on web copy libraylib.bc to libraylib.a
    if platform == Platform::Web && !Path::new(&dst_lib.join("libraylib.a")).exists() {
        std::fs::copy(dst_lib.join("libraylib.bc"), dst_lib.join("libraylib.a"))
            .expect("failed to create wasm library");
    }
    // println!("cmake build {}", c.display());
    println!("cargo:rustc-link-search=native={}", dst_lib.display());
    if platform == Platform::Android {
        println!("cargo:rustc-link-lib=log");
        println!("cargo:rustc-link-lib=android");
        println!("cargo:rustc-link-lib=EGL");
        println!("cargo:rustc-link-lib=GLESv2");
        println!("cargo:rustc-link-lib=OpenSLES");
        println!("cargo:rustc-link-lib=c");
        println!("cargo:rustc-link-lib=m");
    }
}

/// Link the SDL version raylib actually built against.
///
/// raylib's CMake prefers SDL3 via find_package() and falls back to SDL2,
/// then records that choice in the generated `raylib-config.cmake` as a
/// `find_dependency(SDL3 ...)` or `find_dependency(SDL2 ...)` line. Reading
/// it back mirrors raylib's resolution on every platform without relying on
/// pkg-config (which Windows does not ship). We also try to emit the library
/// search path when CMake found SDL in a non-standard prefix (e.g.
/// Homebrew/Linuxbrew), so the final Rust link step can locate it.
#[cfg(all(feature = "sdl", not(feature = "platform_memory")))]
fn emit_sdl_link_lib(dst_lib: &Path) {
    let config = dst_lib.join("cmake/raylib/raylib-config.cmake");
    let contents = std::fs::read_to_string(&config).unwrap_or_else(|e| {
        panic!(
            "failed to read raylib's generated config at {} to determine the \
             SDL version it linked: {e}",
            config.display()
        )
    });
    let sdl_pkg = if contents.contains("find_dependency(SDL3") {
        println!("cargo:rustc-link-lib=SDL3");
        "SDL3"
    } else if contents.contains("find_dependency(SDL2") {
        println!("cargo:rustc-link-lib=SDL2");
        "SDL2"
    } else {
        panic!(
            "raylib was built with PLATFORM=SDL but its config at {} records \
             neither SDL3 nor SDL2",
            config.display()
        );
    };

    if let Some(lib_dir) = find_sdl_link_search_dir(dst_lib, sdl_pkg) {
        println!("cargo:rustc-link-search=native={}", lib_dir.display());
    }
}

#[cfg(all(feature = "sdl", not(feature = "platform_memory")))]
fn find_sdl_link_search_dir(dst_lib: &Path, sdl_pkg: &str) -> Option<PathBuf> {
    use std::process::Command;

    // Try to derive the lib dir from CMake's <PKG>_DIR cache entry, e.g.
    // /prefix/lib/cmake/SDL3 -> /prefix/lib. CMake may find SDL in a prefix
    // that isn't on the default linker search path (Homebrew/Linuxbrew).
    if let Some(build_root) = dst_lib.parent() {
        let cache = build_root.join("build/CMakeCache.txt");
        if let Ok(cache_contents) = std::fs::read_to_string(&cache) {
            let needle = format!("{sdl_pkg}_DIR:PATH=");
            if let Some(line) = cache_contents.lines().find(|l| l.starts_with(&needle)) {
                let dir = PathBuf::from(line.trim_start_matches(&needle));
                if let Some(lib_dir) = sdl_lib_dir_from_cmake_dir(&dir, sdl_pkg) {
                    return Some(lib_dir);
                }
            }
        }
    }

    // Fall back to pkg-config (helpful on Unix when it knows about SDL).
    let pkg = if sdl_pkg == "SDL3" { "sdl3" } else { "sdl2" };
    if let Ok(out) = Command::new("pkg-config")
        .args(["--libs-only-L", pkg])
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for token in stdout.split_whitespace() {
                if let Some(path) = token.strip_prefix("-L") {
                    let p = PathBuf::from(path);
                    if p.is_dir() {
                        return Some(p);
                    }
                }
            }
        }
    }

    None
}

#[cfg(all(feature = "sdl", not(feature = "platform_memory")))]
fn sdl_lib_dir_from_cmake_dir(cmake_dir: &Path, sdl_pkg: &str) -> Option<PathBuf> {
    // Typical layouts: <prefix>/lib/cmake/SDL3 or <prefix>/lib64/cmake/SDL3.
    let lib_names: &[&str] = if sdl_pkg == "SDL3" {
        &["libSDL3.so", "libSDL3.dylib", "SDL3.lib"]
    } else {
        &["libSDL2.so", "libSDL2.dylib", "SDL2.lib"]
    };

    let mut cur = cmake_dir.to_path_buf();
    for _ in 0..4 {
        if !cur.pop() {
            break;
        }
        for name in lib_names {
            if cur.join(name).exists() {
                return Some(cur.clone());
            }
        }
    }
    None
}

fn gen_bindings() {
    let target = env::var("TARGET").expect("Cargo build scripts always have TARGET");
    let (platform, os) = platform_from_target(&target);

    let plat = match platform {
        Platform::Desktop => {
            #[cfg(feature = "platform_memory")]
            {
                "-DPLATFORM_MEMORY"
            }
            #[cfg(not(feature = "platform_memory"))]
            {
                "-DPLATFORM_DESKTOP"
            }
        }
        Platform::RPI => "-DPLATFORM_RPI",
        Platform::Android => "-DPLATFORM_ANDROID",
        Platform::Web => {
            #[cfg(feature = "platform_web_rgfw")]
            {
                "-DPLATFORM_WEB_RGFW"
            }
            #[cfg(not(feature = "platform_web_rgfw"))]
            {
                "-DPLATFORM_WEB"
            }
        }
    };

    let ignored_macros = IgnoreMacros(
        vec![
            "FP_INFINITE".into(),
            "FP_NAN".into(),
            "FP_NORMAL".into(),
            "FP_SUBNORMAL".into(),
            "FP_ZERO".into(),
            "IPPORT_RESERVED".into(),
        ]
        .into_iter()
        .collect(),
    );

    let mut builder = bindgen::Builder::default()
        .header("binding/binding.h")
        .rustified_enum(".+")
        .clang_arg("-std=c99")
        // Point clang at the submoduled raylib headers. Without this, clang
        // falls back to a system-installed raylib.h (e.g. /usr/include) when
        // raygui.h does `#include "raylib.h"`, which silently generates
        // bindings against the wrong version.
        .clang_arg("-I./raylib/src")
        .clang_arg(plat)
        .parse_callbacks(Box::new(ignored_macros));

    if platform == Platform::Desktop && os == PlatformOS::Windows {
        // odd workaround for booleans being broken
        builder = builder.clang_arg("-D__STDC__");
    }

    if platform == Platform::Web {
        builder = builder
            .clang_arg("-fvisibility=default")
            .clang_arg("--target=wasm32-emscripten");
        if let Some(sysroot) = emscripten_sysroot() {
            builder = builder
                .clang_arg(format!("--sysroot={}", sysroot.display()))
                .clang_arg(format!("-I{}", sysroot.join("include").display()));
        }
    }

    // Build
    let bindings = builder.generate().expect("Unable to generate bindings");

    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out_path.join("bindings.rs"))
        .expect("Couldn't write bindings!");
}

fn gen_rgui() {
    // Compile the code and link with cc crate. `raygui.h` does
    // `#include "raylib.h"`, so we need the submoduled raylib src on the
    // include path — otherwise cc falls back to a system install (and
    // fails outright on machines that don't have one, e.g. CI runners).
    #[cfg(target_os = "windows")]
    {
        cc::Build::new()
            .files(vec!["binding/rgui_wrapper.cpp", "binding/utils_log.cpp"])
            .include("binding")
            .include("raylib/src")
            .warnings(false)
            // .flag("-std=c99")
            .extra_warnings(false)
            .compile("rgui");
    }
    #[cfg(not(target_os = "windows"))]
    {
        cc::Build::new()
            .files(vec!["binding/rgui_wrapper.c", "binding/utils_log.c"])
            .include("binding")
            .include("raylib/src")
            .warnings(false)
            // .flag("-std=c99")
            .extra_warnings(false)
            .compile("rgui");
    }
}

fn configure_windows_emscripten_wrappers(target: &str) {
    if !target.contains("wasm32-unknown-emscripten") || !cfg!(windows) {
        return;
    }

    let Some(root) = emscripten_root() else {
        return;
    };

    set_env_if_missing("EMCMAKE", root.join("emcmake.bat"));
    set_env_if_missing("EMMAKE", root.join("emmake.bat"));
}

fn configure_windows_cmake_generator() {
    if !cfg!(windows) || env::var_os("CMAKE_GENERATOR").is_some() {
        return;
    }

    if command_exists("ninja") {
        env::set_var("CMAKE_GENERATOR", "Ninja");
    }
}

/// Inject the MSVC env vars into the build environment for Windows builds.
fn configure_windows_msvc_env(target: &str) {
    if !cfg!(windows) || target.contains("wasm") || !target.contains("msvc") {
        return;
    }

    if env::var_os("INCLUDE").is_some() {
        return;
    }

    let Some(tool) = cc::windows_registry::find_tool(target, "cl.exe") else {
        println!("cargo:warning=could not locate the MSVC toolchain; set up vcvars manually if the build fails");
        return;
    };

    for (key, value) in tool.get_envs() {
        if key.to_string_lossy().eq_ignore_ascii_case("path") {
            let mut combined = value.to_os_string();
            if let Some(existing) = env::var_os("PATH") {
                #[cfg(windows)]
                combined.push(";");
                #[cfg(not(windows))]
                combined.push(":");
                combined.push(existing);
            }
            env::set_var("PATH", combined);
        } else {
            env::set_var(key, value);
        }
    }
}

fn command_exists(name: &str) -> bool {
    env::var_os("PATH")
        .and_then(|paths| {
            env::split_paths(&paths)
                .map(|path| path.join(name))
                .find(|path| {
                    path.is_file()
                        || path.with_extension("exe").is_file()
                        || path.with_extension("bat").is_file()
                        || path.with_extension("cmd").is_file()
                })
        })
        .is_some()
}

fn set_env_if_missing(name: &str, value: PathBuf) {
    if env::var_os(name).is_some() || !value.exists() {
        return;
    }
    env::set_var(name, value);
}

fn emscripten_cmake_flags() -> String {
    "-fwasm-exceptions -sSUPPORT_LONGJMP=wasm".to_string()
}

fn emscripten_sysroot() -> Option<PathBuf> {
    emscripten_root()
        .map(|root| root.join("cache").join("sysroot"))
        .filter(|path| path.join("include").exists())
}

fn emscripten_root() -> Option<PathBuf> {
    if let Some(path) = env::var_os("EMSCRIPTEN") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Some(path);
        }
    }

    if let Some(path) = env::var_os("EMSDK") {
        let path = PathBuf::from(path).join("upstream").join("emscripten");
        if path.exists() {
            return Some(path);
        }
    }

    #[cfg(windows)]
    {
        if let Some(profile) = env::var_os("USERPROFILE") {
            let path = PathBuf::from(profile)
                .join(".local")
                .join("share")
                .join("emsdk")
                .join("upstream")
                .join("emscripten");
            if path.exists() {
                return Some(path);
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(home) = env::var_os("HOME") {
            let path = PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("emsdk")
                .join("upstream")
                .join("emscripten");
            if path.exists() {
                return Some(path);
            }
        }
    }

    None
}

#[cfg(feature = "nobuild")]
fn link(_platform: Platform, _platform_os: PlatformOS) {}

#[cfg(not(feature = "nobuild"))]
fn link(platform: Platform, platform_os: PlatformOS) {
    match platform_os {
        PlatformOS::Windows => {
            println!("cargo:rustc-link-lib=dylib=winmm");
            println!("cargo:rustc-link-lib=dylib=gdi32");
            println!("cargo:rustc-link-lib=dylib=user32");
            println!("cargo:rustc-link-lib=dylib=shell32");
        }
        PlatformOS::Linux => {
            // X11 linking
            #[cfg(not(feature = "wayland"))]
            {
                println!("cargo:rustc-link-search=/usr/local/lib");
                println!("cargo:rustc-link-lib=X11");
            }

            // Wayland linking
            #[cfg(feature = "wayland")]
            {
                println!("cargo:rustc-link-search=/usr/local/lib");
                println!("cargo:rustc-link-lib=wayland-client");
                println!("cargo:rustc-link-lib=glfw"); // Link against locally installed glfw
            }
        }
        PlatformOS::OSX => {
            println!("cargo:rustc-link-search=native=/usr/local/lib");
            println!("cargo:rustc-link-lib=framework=OpenGL");
            println!("cargo:rustc-link-lib=framework=Cocoa");
            println!("cargo:rustc-link-lib=framework=IOKit");
            println!("cargo:rustc-link-lib=framework=CoreFoundation");
            println!("cargo:rustc-link-lib=framework=CoreVideo");
            println!("cargo:rustc-link-lib=framework=QuartzCore");
        }
        _ => (),
    }
    if platform == Platform::Web {
        // Nothing to do here. The link flags raylib needs (USE_GLFW,
        // ASYNCIFY, SUPPORT_LONGJMP, FORCE_FILESYSTEM,
        // EXPORTED_RUNTIME_METHODS, ALLOW_MEMORY_GROWTH) have to live in
        // the consumer's `.cargo/config.toml`: cargo silently drops
        // `cargo:rustc-link-arg` from rlib build scripts. See
        // `book/src/web.md` and `examples/.cargo/config.toml`.
    } else if platform == Platform::RPI {
        println!("cargo:rustc-link-search=/opt/vc/lib");
        println!("cargo:rustc-link-lib=bcm_host");
        println!("cargo:rustc-link-lib=brcmEGL");
        println!("cargo:rustc-link-lib=brcmGLESv2");
        println!("cargo:rustc-link-lib=vcos");
    }

    println!("cargo:rustc-link-lib=static=raylib");
}

#[cfg(not(feature = "nobuild"))]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=./binding/binding.h");
    emit_env_change_triggers();
    let target = env::var("TARGET").expect("Cargo build scripts always have TARGET");

    configure_windows_msvc_env(&target);

    let (platform, platform_os) = platform_from_target(&target);

    let raylib_src = "./raylib";
    if is_directory_empty(raylib_src) {
        panic!("raylib source does not exist in: `raylib-sys/raylib`. Please copy it in");
    }

    // Return early and skip C build steps to optimize docs.rs generation
    if env::var_os("DOCS_RS").is_some() {
        #[cfg(feature = "bindgen")]
        gen_bindings();
        return;
    }

    build_with_cmake(raylib_src);

    gen_bindings();

    link(platform, platform_os);

    gen_rgui();
}

#[cfg(feature = "nobuild")]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=./binding/binding.h");
    emit_env_change_triggers();
    if env::var_os("DOCS_RS").is_some() {
        #[cfg(feature = "bindgen")]
        gen_bindings();
        return;
    }

    let target = env::var("TARGET").expect("Cargo build scripts always have TARGET");

    configure_windows_msvc_env(&target);

    if target.contains("wasm32-unknown-emscripten") {
        if let Err(e) = env::var("EMCC_CFLAGS") {
            if e == std::env::VarError::NotPresent {
                panic!("\nYou must have to set EMCC_CFLAGS yourself to compile for WASM.\n{}{}\"\n",{
                    #[cfg(target_family = "windows")]
                    {"set EMCC_CFLAGS="}
                    #[cfg(not(target_family = "windows"))]
                    {"export EMCC_CFLAGS="}
                },"\"-O3 -sUSE_GLFW=3 -sASSERTIONS=1 -sWASM=1 -sASYNCIFY -sGL_ENABLE_GET_PROC_ADDRESS=1\"");
            } else {
                panic!("\nError regarding EMCC_CFLAGS: {:?}\n", e);
            }
        }
    }

    #[cfg(feature = "bindgen")]
    gen_bindings();

    gen_rgui();
}

fn emit_env_change_triggers() {
    for name in [
        "ANDROID_NDK_HOME",
        "CMAKE_GENERATOR",
        "DOCS_RS",
        "EMCC_CFLAGS",
        "EMCMAKE",
        "EMMAKE",
        "EMSDK",
        "EMSCRIPTEN",
        "HOME",
        "OS",
        "PATH",
        "USERPROFILE",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
}

#[must_use]
/// returns false if the directory does not exist
fn is_directory_empty(path: &str) -> bool {
    match std::fs::read_dir(path) {
        Ok(mut dir) => dir.next().is_none(),
        Err(_) => true,
    }
}

// run_command runs a command to completion or panics. Used for running curl and powershell.
fn run_command(cmd: &str, args: &[&str]) {
    use std::process::Command;
    match Command::new(cmd).args(args).output() {
        Ok(output) => {
            if !output.status.success() {
                let error = std::str::from_utf8(&output.stderr).unwrap();
                panic!("Command '{}' failed: {}", cmd, error);
            }
        }
        Err(error) => {
            panic!("Error running command '{}': {:#}", cmd, error);
        }
    }
}

fn platform_from_target(target: &str) -> (Platform, PlatformOS) {
    let platform = if target.contains("wasm") {
        Platform::Web
    } else if target.contains("armv7-unknown-linux") {
        Platform::RPI
    } else if target.contains("android") {
        Platform::Android
    } else {
        Platform::Desktop
    };

    let platform_os = if platform == Platform::Desktop {
        // Determine PLATFORM_OS in case PLATFORM_DESKTOP selected
        if env::var("OS")
            .unwrap_or("".to_owned())
            .contains("Windows_NT")
            || env::var("TARGET")
                .unwrap_or("".to_owned())
                .contains("windows")
        {
            // No uname.exe on MinGW!, but OS=Windows_NT on Windows!
            // ifeq ($(UNAME),Msys) -> Windows
            PlatformOS::Windows
        } else {
            let un: &str = &uname();
            match un {
                "Linux" => PlatformOS::Linux,
                "FreeBSD" => PlatformOS::BSD,
                "OpenBSD" => PlatformOS::BSD,
                "NetBSD" => PlatformOS::BSD,
                "DragonFly" => PlatformOS::BSD,
                "Darwin" => PlatformOS::OSX,
                _ => panic!("Unknown platform {}", uname()),
            }
        }
    } else if platform == Platform::RPI {
        let un: &str = &uname();
        if un == "Linux" {
            PlatformOS::Linux
        } else {
            PlatformOS::Unknown
        }
    } else {
        PlatformOS::Unknown
    };

    (platform, platform_os)
}

fn uname() -> String {
    use std::process::Command;
    String::from_utf8_lossy(
        &Command::new("uname")
            .output()
            .expect("failed to run uname")
            .stdout,
    )
    .trim()
    .to_owned()
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::upper_case_acronyms)]
enum Platform {
    Web,
    Desktop,
    Android,
    RPI, // raspberry pi
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::upper_case_acronyms)]
enum PlatformOS {
    Windows,
    Linux,
    BSD,
    OSX,
    Unknown,
}

#[derive(Debug, PartialEq)]
enum LibType {
    Static,
    _Shared,
}

#[derive(Debug, PartialEq)]
enum BuildMode {
    Release,
    Debug,
}

struct BuildSettings {
    pub platform: Platform,
    pub platform_os: PlatformOS,
    pub bundled_glfw: bool,
}
