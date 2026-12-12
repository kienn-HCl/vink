{
  description = "vink - vim-like keyboard-driven vector drawing tool";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  # Rust は rust-toolchain.toml の版を使う。CI (rustup) と同じファイルを読むため。
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      forAllSystems = f:
        nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ]
          (system: f (import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          }));
    in
    {
      devShells = forAllSystems (pkgs:
        let
          # winit と softbuffer の実行時に dlopen されるライブラリ群
          runtimeLibs = with pkgs; [
            wayland
            libxkbcommon
            libx11
            libxcb
            libxcursor
            libxi
            libxrandr
          ];
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              # rustc / cargo / rustfmt / clippy。版は rust-toolchain.toml で固定する。
              # override の extensions は toml の components を置き換えるので、
              # rustfmt と clippy もここに並べる。
              ((rust-bin.fromRustupToolchainFile ./rust-toolchain.toml).override {
                extensions = [ "rustfmt" "clippy" "rust-src" "rust-analyzer" ];
              })
              pkg-config
              # 実機動作確認 (tools/drive.sh)。キー送出と画像の切り出しに使う。
              # 画面の取得とウィンドウの操作は、動いているコンポジタ側に頼る。
              wtype
              wl-clipboard
              (python3.withPackages (ps: [ ps.pillow ]))
              # 画面の無いマシンでの動作確認 (tools/headless.sh)。ヘッドレスの sway に
              # vink を出し、grim で撮って wf-recorder で録る。描画は CPU なので GPU は要らない。
              sway
              grim
              wf-recorder
              ffmpeg-headless
            ];
            buildInputs = runtimeLibs;
            shellHook = ''
              # 上のライブラリはリンクではなく dlopen で読まれるので、実行時に見えるようにする。
              # GPU ドライバは使わないので、ホストのライブラリパスは足さない。
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}"

              # cargo はサブプロセスの PATH 先頭に $CARGO_HOME/bin を足す。
              # ホストに rustup が入っていると ~/.cargo/bin の shim が先に見つかり、
              # cargo clippy がこのシェルではなく rustup 側の古いツールチェーンを使ってしまう。
              # CARGO_HOME を分けて、常にこのシェルの rustc/clippy だけを使わせる。
              export CARGO_HOME="''${XDG_CACHE_HOME:-$HOME/.cache}/vink/cargo"
            '';
          };
        });
    };
}
