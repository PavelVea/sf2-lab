@echo off
setlocal
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust and Cargo are required. Install from https://rustup.rs/
  exit /b 1
)
python -c "import base64,pathlib; p=pathlib.Path('.github/ci/sources-0.4.3.tar.gz'); p.write_bytes(base64.b64decode(p.read_text('ascii')))"
if errorlevel 1 exit /b %errorlevel%
tar -xzf .github\ci\sources-0.4.3.tar.gz
if errorlevel 1 exit /b %errorlevel%
cargo test --release
if errorlevel 1 exit /b %errorlevel%
cargo build --release
if errorlevel 1 exit /b %errorlevel%
echo Built target\release\sf2lab-studio.exe and sf2lab.exe
