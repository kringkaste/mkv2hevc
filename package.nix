{
  lib,
  rustPlatform,
  makeWrapper,
  ffmpeg,
}:

let
  cargoToml = lib.importTOML ./Cargo.toml;
in
rustPlatform.buildRustPackage {
  pname = cargoToml.package.name;
  version = cargoToml.package.version;

  # Only what the build needs, so target/ and dist/ never end up in the store.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./build.rs
      ./locales
      ./src
      ./config.example.toml
      ./LICENSE
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];

  # Bundle ffmpeg/ffprobe; [tools] in the config can still point elsewhere.
  postInstall = ''
    wrapProgram $out/bin/mkv2hevc --prefix PATH : ${lib.makeBinPath [ ffmpeg ]}
    install -Dm644 config.example.toml -t $out/share/doc/mkv2hevc
    install -Dm644 LICENSE -t $out/share/licenses/mkv2hevc
  '';

  meta = {
    description = "TUI for batch-converting MakeMKV DVD rips to H.265";
    license = lib.licenses.mit;
    mainProgram = "mkv2hevc";
    platforms = lib.platforms.linux;
  };
}
