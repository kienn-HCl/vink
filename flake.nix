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
          # winit/wgpu (vello) の実行時に dlopen されるライブラリ群
          runtimeLibs = with pkgs; [
            wayland
            libxkbcommon
            vulkan-loader
            libGL
            libx11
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
              # vink を出し、grim で撮って wf-recorder で録る。GPU は lavapipe で代える。
              sway
              grim
              wf-recorder
              ffmpeg-headless
            ];
            # lavapipe (CPU で動く Vulkan) の ICD。tools/headless.sh が VK_DRIVER_FILES に渡す。
            # 全体には効かせない。GPU のあるマシンでは本物のドライバを使いたいため。
            VINK_LAVAPIPE_ICD = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
            buildInputs = runtimeLibs;
            shellHook = ''
              # 末尾のホストライブラリパスは非NixOSホスト対策:
              # GPUドライバ (Vulkan ICD の実体) は nixpkgs 側では供給できないので、
              # ホストのものを dlopen できるようにする。これが無いと wgpu の
              # surface 生成が FailedToCreateSurfaceForAnyBackend で失敗する。
              #
              # パスはディストリ依存。Fedora/RHEL 系は /usr/lib64、
              # Debian/Ubuntu 系は /usr/lib/x86_64-linux-gnu。
              # NixOS では不要 (存在しないパスなので付けたままでも無害)。
              # 環境ごとに切り替えるのが面倒なら nixGL を挟む手もある。
              #
              # ホストに Vulkan ドライバの登録 (ICD) が無いなら足さない。足しても GPU の
              # 役に立たないうえ、ホストの libc.so.6 まで拾ってしまい、ホストの glibc が
              # nixpkgs より古いとシェル内の rm や bash がすべて落ちる。
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}"
              if [ -d /usr/share/vulkan/icd.d ] || [ -d /etc/vulkan/icd.d ]; then
                export LD_LIBRARY_PATH="$LD_LIBRARY_PATH:/usr/lib64"
              fi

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
