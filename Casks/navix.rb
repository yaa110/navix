cask "navix" do
  arch arm: "aarch64", intel: "x86_64"

  version "1.11.0"
  sha256 arm:   "ccff4cdf619179e784bbbe6fc5ff78e2be01349298ec3dbde1a5ef7e242e93b6",
         intel: "12671c1018ca620f9b3128d2368bc0d63381940577ce74e9484817801e886d6a"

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
