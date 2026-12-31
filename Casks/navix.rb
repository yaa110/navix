cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.9.2"
  sha256 arm:   "06dff8379b19492f0ab45ef98e0fa00a46eccc2423bbe60fc992e2ebb047d095",
         intel: "f0962d07526adc603340f432209be2ecaebfc90e8870f2ca4f46f280925feda3"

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
