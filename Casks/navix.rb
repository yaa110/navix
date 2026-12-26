cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.1.0"
  sha256 arm:   "a9c8ee4f1a5d53a97f6b8a34a8c0e2fa27a25601965efef36847029617955b9d",
         intel: "4cfa1cbd2aca0fdc90eaf1e484f9d2b55671b4d4198d6ff3948816af61dcb66c"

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
