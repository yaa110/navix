cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.3.2"
  sha256 arm:   "cd5073cbb9716920e4efe6af4ae07ccbfc47737bce5a944953dcf9c0b61c87aa",
         intel: "7681cec1339d0a4ce323e690251dd746796ff33810e24cf0569c66a504280440"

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
