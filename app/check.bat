@echo off
echo BATCH_RUNNING
echo BATCH_RUNNING > /c/Users/liyan/OneDrive/Documents/GitHub/Stillkeep/app/bat-log.txt
call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvarsall.bat" x64 >nul 2>&1
echo VCVARS_DONE >> /c/Users/liyan/OneDrive/Documents/GitHub/Stillkeep/app/bat-log.txt
"C:\Users\liyan\.cargo\bin\cargo.exe" check --manifest-path src-tauri/Cargo.toml >> /c/Users/liyan/OneDrive/Documents/GitHub/Stillkeep/app/bat-log.txt 2>&1
echo CARGO_DONE >> /c/Users/liyan/OneDrive/Documents/GitHub/Stillkeep/app/bat-log.txt
