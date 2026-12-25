class Zepix < Formula
  desc "High-performance, GPU-accelerated terminal emulator written in Rust"
  homepage "https://github.com/zepixterm/zepix"
  version "1.0.0"
  license "MIT"

  head "https://github.com/zepixterm/zepix.git", branch: "main"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/zepixterm/zepix/releases/download/v#{version}/zepix-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_MACOS_ARM64_SHA256"
    else
      url "https://github.com/zepixterm/zepix/releases/download/v#{version}/zepix-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_MACOS_X86_64_SHA256"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/zepixterm/zepix/releases/download/v#{version}/zepix-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_ARM64_SHA256"
    else
      url "https://github.com/zepixterm/zepix/releases/download/v#{version}/zepix-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_X86_64_SHA256"
    end
  end

  depends_on "rust" => :build if build.head?

  def install
    if build.head?
      system "cargo", "install", *std_cargo_args
    else
      bin.install "zepix"
      if OS.linux?
        (share/"applications").install "zepix.desktop" if File.exist?("zepix.desktop")
        (share/"icons/hicolor/256x256/apps").install "icon-256.png" => "zepix.png" if File.exist?("icon-256.png")
      end
    end
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/zepix --version")
  end
end
