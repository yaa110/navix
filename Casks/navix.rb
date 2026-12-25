cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.0.3"
  sha256 arm:   "REPLACE_WITH_MACOS_ARM64_SHA256",
         intel: "REPLACE_WITH_MACOS_X86_64_SHA256"

  url "https://github.com/yaa110/navix/releases/download/v#{version}/navix-v#{version}-#{arch}-apple-darwin.tar.gz"
  name "Navix"
  desc "High-performance, GPU-accelerated terminal emulator written in Rust"
  homepage "https://github.com/yaa110/navix"

  app "Navix.app"
  binary "#{appdir}/Navix.app/Contents/MacOS/navix"

  zap trash: [
    "~/Library/Application Support/org.navix.term",
  ]
end
