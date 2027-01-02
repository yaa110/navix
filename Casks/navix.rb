cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.11.2"
  sha256 arm:   "116459f0a646bd2fbf3fb47baefe740272c60fc87273c8969bef9a7004fd6f04",
         intel: "168f86756ca8bad24f5a2b861de073f0f955ecb753196828c8526ba36f6d4858"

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
