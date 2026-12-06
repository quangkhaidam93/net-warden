class NetWarden < Formula
  desc "Home network monitor & manager for OpenWrt + Synology NAS with AI HTML reports"
  homepage "https://github.com/quangkhaidam93/net-warden"
  version "0.1.3"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-aarch64-apple-darwin.tar.gz"
      sha256 "adda15a52d1eca5d58a8b34519533e69962f9d6a8eada5403962e631b22b42c9"
    else
      url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-apple-darwin.tar.gz"
      sha256 "f668140599e4023255df9f803b4fb75ed722c5c5b05caa2924dbc6c47129080e"
    end
  end

  on_linux do
    url "https://github.com/quangkhaidam93/net-warden/releases/download/v#{version}/net-warden-x86_64-unknown-linux-gnu.tar.gz"
    sha256 "ea98c71da0a424c15b90085d6dab0fdaf8e37577b94ece01f1b474ee46096ca9"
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
