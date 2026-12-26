cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.2.2"
  sha256 arm:   "c2da1128a3c252f57a298918e1489d7b6652a30f7bc1d7cc2bf5928a9d9c4bb5",
         intel: "9210c897e5087b8eecfbf94987cb4d4c4392b660fdf92cfb6235a80927ae5917"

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
