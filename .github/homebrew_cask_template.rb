cask "seasoncat" do
  version "VERSION"

  on_macos do
    arch arm: "arm64", intel: "amd64"

    sha256 arm:   "ARM_SHA256",
           intel: "AMD_SHA256"

    url "https://github.com/koko123as/LineCat/releases/download/v#{version}/SeasonCat-#{version}-macos-#{arch}.dmg"
  end

  name "SeasonCat"
  desc "Multi-platform proxy client based on the Concord core"
  homepage "https://github.com/koko123as/LineCat"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on :macos

  app "SeasonCat.app"

  postflight_steps do
    run "/usr/bin/xattr",
        args:           ["-rd", "com.apple.quarantine", "{{appdir}}/SeasonCat.app"],
        writable_paths: ["SeasonCat.app"],
        writable_base:  :appdir
  end

  uninstall quit: [
    "com.season.cat",
    "com.follow.clash",
  ]

  # com.follow.clash is the bundle id releases used before com.season.cat.
  zap trash: [
    "~/Library/Application Support/com.season.cat",
    "~/Library/Caches/com.season.cat",
    "~/Library/Preferences/com.season.cat.plist",
    "~/Library/Saved Application State/com.season.cat.savedState",
    "~/Library/Application Support/com.follow.clash",
    "~/Library/Caches/com.follow.clash",
    "~/Library/Preferences/com.follow.clash.plist",
    "~/Library/Saved Application State/com.follow.clash.savedState",
  ]
end
