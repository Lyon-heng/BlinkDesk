@echo off
cd /d "G://远程连接//pc-host"
cargo build --release --bin pc-agent
exit /b %errorlevel%
