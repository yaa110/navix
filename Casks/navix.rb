cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.6.6"
  sha256 arm:   "abe4ea302326c6fa418b994386a05a55098a789a00be4e77bc36b3f933b3891d",
         intel: "ac234e4ed4859bb6625f6fbe29e4d02b6d772edecedd5496d9d0414e4656919b"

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
