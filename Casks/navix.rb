cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.11.1"
  sha256 arm:   "3c3ba1b2c28b76c02b0f04f04e42d14459fa3d5edd59503e361dc884dde0f04f",
         intel: "93e418af9c58066a97ef272fe5f08e789696465efc5de43afaa433d0d7f07bc9"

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
