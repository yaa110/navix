cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.9.3"
  sha256 arm:   "6cc9ef4d57eac52688a0639cb4e342c608dcc17160d3921b8bdd65b3d0526477",
         intel: "2ba4a0d9a1c0e71d25ff27d31e4d6abdb7cf6011ea2f3e96152c88fa263d9ad3"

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
