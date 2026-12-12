class AniTui < Formula
  desc "A Netflix-inspired TUI for anime streaming"
  homepage "https://github.com/silent9669/ani-tui"
  url "https://github.com/silent9669/ani-tui/archive/refs/tags/v3.8.1.tar.gz"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  license "MIT"
  head "https://github.com/silent9669/ani-tui.git", branch: "master"

  depends_on "rust" => :build
  depends_on "chafa"
  depends_on "mpv"

  def install
    system "cargo", "install", *std_cargo_args
  end

  def caveats
    <<~EOS
      ani-tui has been installed!
      
      Usage:
        ani-tui              # Start the app
        ani-tui -q "naruto"  # Search immediately
      
      Run 'ani-tui --help' for more options.
    EOS
  end

  test do
    system "#{bin}/ani-tui", "--version"
  end
end