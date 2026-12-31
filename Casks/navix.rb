cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.9.4"
  sha256 arm:   "b97f987a6c31863ccbf4afc43e17fa72f78a535a1b9742c37eeaaa79c9863398",
         intel: "943f206d8f15bdf39cab33030f6e2e5cc1ef95ec88720db183224272b7758ad8"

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
