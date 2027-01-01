cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.10.2"
  sha256 arm:   "ab19b8ed4bd63e0ebcd23219ab81f6268edbf1fde35e1a094c118a67f5845194",
         intel: "029286c3dee94d54d5386f0285a0cda72c66b46579e6d8c0495e65c216a0cb59"

  url "https://github.com/yaa110/navix/releases/download/v#{version}/navix-#{arch}-apple-darwin.tar.gz"
  name "Navix"
  desc "High-performance, GPU-accelerated terminal emulator written in Rust"
  homepage "https://github.com/yaa110/navix"

  app "Navix.app"
  binary "#{appdir}/Navix.app/Contents/MacOS/navix"

  zap trash: [
    "~/Library/Application Support/org.navix.term",
  ]
end
