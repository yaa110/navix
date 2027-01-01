cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.10.3"
  sha256 arm:   "af47aa4bdcb6fbbd4aa1d4dec2b775396b49fd918dce4c28a2751ce2f0488b48",
         intel: "f3612035101c17f56b88e7895142735daac903235fc31500ede9357f396c2200"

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
