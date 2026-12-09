class NetWarden < Formula
  desc "Home network monitor & manager for OpenWrt + Synology NAS with AI HTML reports"
  homepage "https://github.com/quangkhaidam93/net-warden"
  version "0.1.9"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-aarch64-apple-darwin.tar.gz"
      sha256 "c128d8e1c0a8c803f3c8bbedee5883cc98ed97222c3519030fd71f2aa32f3749"
    else
      url "https://github.com/quangkhai/net-warden/releases/download/v#{version}/net-warden-x86_64-apple-darwin.tar.gz"
      sha256 "a2c94300cf3272e34f002ef74790213957a71780dec10694f027c6dae69786ae"
    end
  end

  on_linux do
    url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "80d4ea45465a3297c2b3d120d1f3c09b7cb9d3a6cac8e2e3a89c63da8cacddc4"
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
