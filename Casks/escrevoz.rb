cask "escrevoz" do
  version "0.10.5"
  sha256 "9c36e1ac909a76a9c64421a4093a4ffd06be2133e5109ef125aa7a8e83f4e3f1"

  url "https://github.com/LimaJoota/escrevoz/releases/download/v#{version}/Escrevoz_#{version}_aarch64.dmg"
  name "Escrevoz"
  desc "Ditado por voz de graça e sem internet"
  homepage "https://github.com/LimaJoota/escrevoz"

  depends_on arch: :arm64
  depends_on :macos

  app "Escrevoz.app"

  # The app has no paid Apple notarization yet, so Gatekeeper would block the first launch.
  # shortcut: assumes the default /Applications appdir, until the app is notarized.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "/Applications/Escrevoz.app"], must_succeed: false
  end
end
