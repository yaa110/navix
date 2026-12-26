cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.1.2"
  sha256 arm:   "3b6c46ff8ddf85e54eb397b29063ec7118c65a1e57ee86a9c605b06442c0d6b7",
         intel: "5d9f95d35c075f22a0ff731c658fc43cc2c7e53743d298f55af25c6455768e15"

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
