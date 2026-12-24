{ pkgs ? import <nixpkgs> { } }:

pkgs.mkShell {
  packages = with pkgs; [
    rustc
    cargo
    clippy
    rustfmt
    rust-analyzer
    pkg-config
    ffmpeg-full # includes libx265 and all required filters (idet, bwdif, fieldmatch)
    tmux
  ];

  RUST_BACKTRACE = "1";
  # Only for scripts/build-static.sh. Not in packages, otherwise the regular
  # (dynamic) build would link against the static libc as well.
  GLIBC_STATIC_LIB = "${pkgs.glibc.static}/lib";
}
