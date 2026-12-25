cask "navix" do
  version :latest
  sha256 :no_check

  url "https://github.com/yaa110/navix/archive/refs/heads/main.tar.gz"
  name "Navix"
  desc "High-performance, GPU-accelerated terminal emulator written in Rust"
  homepage "https://github.com/yaa110/navix"

  depends_on formula: "rust"

  preflight_steps do
    run "/bin/bash",
        args: [
          "{{staged_path}}/navix-main/scripts/build-macos-app.sh",
          "{{staged_path}}/navix-main",
          "{{staged_path}}/Navix.app",
        ]
  end

  app "Navix.app"
  binary "#{appdir}/Navix.app/Contents/MacOS/navix"

  zap trash: [
    "~/Library/Application Support/org.navix.term",
  ]
end
