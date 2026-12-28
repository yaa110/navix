cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.6.7"
  sha256 arm:   "f6090acb6e52a22ce001199591958660152775c2792a16d33f8c38bb76a6d639",
         intel: "0ff138903f40546f1f5b18c806b5f38d6b8242eb4bab660768d3f58f23fde5ec"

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
