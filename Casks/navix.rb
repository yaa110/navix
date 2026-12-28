cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.6.3"
  sha256 arm:   "b114cf14707b3c1b645a42a783e2c8b04c3e0f35a08071e2c8d4c47c090b8d5b",
         intel: "4e4dfb4b22c402ece857d6ade0d7a7ce5ea455a1c8665b075c69b8a5dbdc01ed"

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
