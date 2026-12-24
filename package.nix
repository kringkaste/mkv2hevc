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

  # Nur was der Build braucht – target/ und dist/ landen so nie im Store.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      ./config.example.toml
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];

  # ffmpeg/ffprobe mitliefern; andere Pfade gehen weiter über [tools] in der Config.
  postInstall = ''
    wrapProgram $out/bin/mkv2hevc --prefix PATH : ${lib.makeBinPath [ ffmpeg ]}
    install -Dm644 config.example.toml -t $out/share/doc/mkv2hevc
  '';

  meta = {
    description = "TUI zum Konvertieren von MakeMKV-DVD-Rips nach H.265 im Batch";
    mainProgram = "mkv2hevc";
    platforms = lib.platforms.linux;
  };
}
