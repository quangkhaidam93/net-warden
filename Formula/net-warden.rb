class NetWarden < Formula
  desc "Home network monitor & manager for OpenWrt + Synology NAS with AI HTML reports"
  homepage "https://github.com/quangkhaidam93/net-warden"
  version "0.1.7"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-aarch64-apple-darwin.tar.gz"
      sha256 "d3aeb05c35987911f681faa6348b19ebe7a47a34d964782d121ca879826a1b81"
    else
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-apple-darwin.tar.gz"
      sha256 "769c9fcd8a6919483216f93cc489a713b015848f284182b9a1c7a99ca1d376a6"
    end
  end

  on_linux do
    url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "4fe2d66dc69b70a81aa50c96ae524a7e61e45dd44cf68b02a5fb8dd05dc9fff1"
  end

  def install
    bin.install "net-warden"
  end

  service do
    run [opt_bin/"net-warden", "serve"]
    keep_alive true
    log_path var/"log/net-warden.log"
    error_log_path var/"log/net-warden.err.log"
  end

  test do
    assert_match "net-warden", shell_output("#{bin}/net-warden --version")
  end
end
