cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.8.4"
  sha256 arm:   "85cbf509193d29f426e91ed8bd63bb9cb3e82834dd06bb0806602efdec7ef1e3",
         intel: "ef94082adb9ed3b832484a7f4138857bce85c17bade41448416da19bafb16a60"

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
