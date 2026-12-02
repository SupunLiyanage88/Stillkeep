@echo off
call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvarsall.bat" x64
"C:\Users\liyan\.cargo\bin\cargo.exe" check --manifest-path "C:\Users\liyan\OneDrive\Documents\GitHub\Stillkeep\app\src-tauri\Cargo.toml"
