class AniTui < Formula
  desc "A Netflix-inspired TUI for anime streaming"
  homepage "https://github.com/silent9669/ani-tui"
  url "https://github.com/silent9669/ani-tui/archive/refs/tags/v4.2.0.tar.gz"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  license "MIT"
  head "https://github.com/silent9669/ani-tui.git", branch: "master"

  depends_on arch: :x86_64
  depends_on macos: [
    :sonoma, # macOS 14
    :sequoia, # macOS 15
  ]
  depends_on "rust" => :build
  depends_on "mpv"

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    system "#{bin}/ani-tui", "--version"
  end
end
