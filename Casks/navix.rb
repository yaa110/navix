cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.2.0"
  sha256 arm:   "417ad9c6ee04b6b1f16d9a7820a43e814b7e0857466bdb56a835f2e599071cb4",
         intel: "ced31ab4762c91d9657c89e8695e87db8d7bfe3ed19705347095a5e28f32341b"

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
