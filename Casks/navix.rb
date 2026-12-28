cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.6.4"
  sha256 arm:   "6f83c2e10780c18dd646f3a0ff5e5d5f193ca5fdcc4515d1b94c92912f352bd8",
         intel: "902bca70c5d246d55ff1030dd379edd396b83474e7ec505238a1c32c54d1b5c6"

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
