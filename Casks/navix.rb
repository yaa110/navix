cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.10.1"
  sha256 arm:   "4e116eb780e594c9d69f712e57209cd8468c68feb7bb0f13f344feeb844ceb23",
         intel: "561abb85a7b28ce44a64ce7ed3c755b5d14cdb6024a9b9098fc8d121032be765"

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
