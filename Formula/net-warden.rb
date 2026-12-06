class NetWarden < Formula
  desc "Home network monitor & manager for OpenWrt + Synology NAS with AI HTML reports"
  homepage "https://github.com/quangkhaidam93/net-warden"
  version "0.1.2"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-aarch64-apple-darwin.tar.gz"
      sha256 "859f5b8c07c8836122d64aab1882eb6c9b0f5ab64874cd371de848b36957aa8d"
    else
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-apple-darwin.tar.gz"
      sha256 "21a38e4d6a21812ba4eb687a1f2b8560c38a4b3715669b151860a4d0e7780327"
    end
  end

  on_linux do
    url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "ec2fa262b94423298da63cc80ec5f5f7aab7d8a793d4c7841a001ce3c5eee509"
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
