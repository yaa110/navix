cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.8.5"
  sha256 arm:   "97fdb6bf60e612a5e5fd00ddb876d995c02f58ff7a1677cd85c3add208d49704",
         intel: "dd1b4e02b81ac441a07253ddca83087e52bdb4c94a3b62a9e46775b7cffcc781"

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
