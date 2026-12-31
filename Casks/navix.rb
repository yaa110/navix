cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.10.0"
  sha256 arm:   "1308d77a0e092e07b1cc8d4dbb33e8ef5c7809fbca37efbdb6f60fb696c5b114",
         intel: "5578291a4e0db5109d83c82755157ddaed17b1fbea564f48b658bb8134d59ba1"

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
