# La formule du tap gloiiire/homebrew-pommier — ce fichier en est la source.
# `scripts/publier.sh` y met à jour la version et les trois empreintes.
#
# **Le binaire de la release, pas une compilation.** Jusqu'au 10 décembre 2026, la
# formule compilait les sources, donc déclarait `depends_on "rust" => :build`.
# Homebrew installait alors son propre `rust`, qui prenait `/opt/homebrew/bin`
# devant rustup — sans aucune cible croisée. Le 10 décembre 2026, un
# déploiement d'ONT vers Linux ARM a cassé sur `can't find crate for std` à
# cause de lui, et `brew uninstall rust` était refusé à cause de cette ligne.
# Les binaires que la CI construit, attestés et empreintés, sont ceux-là
# mêmes qu'on installe ici : plus rien à compiler, plus de `rust`.
class Pommier < Formula
  desc "App Store Connect from any terminal: versions, Asset Library, version guard"
  homepage "https://github.com/gloiiire/pommier"
  version "1.0.5"
  license "MIT"

  on_macos do
    # La release ne construit pas de binaire Intel.
    depends_on arch: :arm64
    on_arm do
      url "https://github.com/gloiiire/pommier/releases/download/v1.0.5/pommier-1.0.5-aarch64-apple-darwin.tar.gz"
      sha256 "7c68c06a7e17506f76a0bdc580df60ab6b0b1aa01568add242c4645b1d4623d3"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/gloiiire/pommier/releases/download/v1.0.5/pommier-1.0.5-aarch64-unknown-linux-musl.tar.gz"
      sha256 "fab9f505cbd8cb90cdd27e1f964191cedfefd8c067860e72264d95b55677c5be"
    end
    on_intel do
      url "https://github.com/gloiiire/pommier/releases/download/v1.0.5/pommier-1.0.5-x86_64-unknown-linux-musl.tar.gz"
      sha256 "9657d3a277bc606ec540f4060a576818f3339b104f2e0601b5387b5e754b0629"
    end
  end

  def install
    bin.install "pommier"
    generate_completions_from_executable(bin/"pommier", "completions")
  end

  def caveats
    <<~EOS
      Import your App Store Connect API key, then check it:
        pommier config key ~/Downloads/AuthKey_XXXXXXXXXX.p8
        pommier config issuer <ISSUER_ID>
        pommier config app com.example.App
        pommier config check

      Kiro (Amazon) autocomplete — install the spec once; pommier keeps it
      up to date by itself after every upgrade:
        pommier completions kiro --install
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/pommier --version")
    assert_match "App Store Connect from any terminal", shell_output("#{bin}/pommier --help")
    # Sans identifiants, une erreur nommée — jamais une panique.
    output = shell_output("HOME=#{testpath} #{bin}/pommier versions --app com.example.App --json 2>&1", 1)
    assert_match "no-credentials", output
  end
end
