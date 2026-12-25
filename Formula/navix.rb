class Navix < Formula
  desc "High-performance, GPU-accelerated terminal emulator written in Rust"
  homepage "https://github.com/yaa110/navix"
  url "https://github.com/yaa110/navix.git", branch: "main"
  version "main"
  license "MIT"

  depends_on "rust" => :build

  on_linux do
    depends_on "pkg-config" => :build
    depends_on "fontconfig"
    depends_on "freetype"
    depends_on "libx11"
    depends_on "libxcb"
    depends_on "libxcursor"
    depends_on "libxi"
    depends_on "libxkbcommon"
    depends_on "libxrandr"
    depends_on "wayland"
  end

  def install
    system "cargo", "install", *std_cargo_args
    if OS.linux?
      (share/"applications").install "assets/navix.desktop" if File.exist?("assets/navix.desktop")
      (share/"icons/hicolor/256x256/apps").install "assets/icon-256.png" => "navix.png" if File.exist?("assets/icon-256.png")
    end
  end

  test do
    assert_match "navix", shell_output("#{bin}/navix --version")
  end
end
