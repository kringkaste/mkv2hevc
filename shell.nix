{ pkgs ? import <nixpkgs> { } }:

pkgs.mkShell {
  packages = with pkgs; [
    rustc
    cargo
    clippy
    rustfmt
    rust-analyzer
    pkg-config
    ffmpeg-full # enthält libx265 und alle benötigten Filter (idet, bwdif, fieldmatch)
    tmux
  ];

  RUST_BACKTRACE = "1";
  # Nur für scripts/build-static.sh – nicht in packages, sonst linkt auch der
  # normale (dynamische) Build gegen die statische libc.
  GLIBC_STATIC_LIB = "${pkgs.glibc.static}/lib";
}
