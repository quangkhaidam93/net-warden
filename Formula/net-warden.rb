class NetWarden < Formula
  desc "Home network monitor & manager for OpenWrt + Synology NAS with AI HTML reports"
  homepage "https://github.com/quangkhaidam93/net-warden"
  version "0.1.0"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_ACTUAL_SHA256_ARM64"
    else
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_ACTUAL_SHA256_X86_64"
    end
  end

  on_linux do
    url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "REPLACE_WITH_ACTUAL_SHA256_LINUX"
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
