<img width="1000" height="500" alt="KGet Banner" src="https://github.com/user-attachments/assets/d0888e3f-90a2-42d6-a9aa-b216dc36f1f4" />

# KGet v1.11.0

**Um gerenciador de downloads rápido e moderno escrito em Rust.**  
HTTP/HTTPS · FTP/SFTP · WebDAV · BitTorrent · Metalink · yt-dlp · Hugging Face · Ollama · CLI · TUI · GUI · MCP · Biblioteca

[English](../README.md) | [Português](README.pt-BR.md) | [Español](README.es.md)


> A **1.11** deixa a retomada mais segura: um download retomado não termina mais como completo com parte do arquivo
> faltando, e cada gravação de uma transmissão ao vivo fica em um arquivo próprio. Um torrent que não recebe dados
> termina com erro em vez de esperar para sempre, e o `kget --remux` copia um arquivo de mídia para outro formato sem
> recodificar.
> **Windows, instalado pelo `.msi`:** feche todo KGet aberto antes de atualizar da 1.10.0.
> **Quem vem da 1.9:** segredos como `?token=...` são removidos dos links que já estão no histórico, e isso não pode ser
> desfeito. Para mantê-los, [desligue a opção antes de atualizar](#segredos-em-links). Veja o
> [CHANGELOG](CHANGELOG.pt-BR.md).

---

## Baixar o KGet

| Sistema | Download | Como instalar |
|---------|----------|---------------|
| macOS 13+ (Apple Silicon) | [KGet para macOS (.dmg)](https://github.com/davimf721/KGet/releases/latest/download/KGet-macOS.dmg) | Abra e arraste o KGet para Aplicativos |
| Windows 10 / 11 (x64) | [Instalador do KGet (.msi)](https://github.com/davimf721/KGet/releases/latest/download/KGet-windows-x64.msi) | Execute; ele coloca o KGet no menu Iniciar. Não é assinado, então o SmartScreen pode perguntar: **Mais informações**, **Executar assim mesmo** |
| Windows, com o Scoop | `scoop bucket add kget https://github.com/davimf721/scoop-kget` e depois `scoop install kget` | Instala o comando `kget` e o app (menu Iniciar, em Scoop Apps), sem precisar de administrador. Não registra os links `kget://` |
| Windows, com o winget | `winget install davimf721.KGet` | **Em revisão, ainda não disponível:** [winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773). Instala o `.msi` acima, com os links `kget://` |
| Linux x86_64, qualquer distro | [AppImage do KGet](https://github.com/davimf721/KGet/releases/latest/download/KGet-x86_64.AppImage) | `chmod +x KGet-x86_64.AppImage` e execute |
| Debian, Ubuntu (x86_64) | [Pacote do KGet (.deb)](https://github.com/davimf721/KGet/releases/latest/download/kget_amd64.deb) | `sudo apt install ./kget_amd64.deb` |
| Só a linha de comando | `brew install davimf721/kget/kget` ou `cargo install Kget` | Ou um binário único para o seu sistema na [última release](https://github.com/davimf721/KGet/releases/latest) |

Os links apontam sempre para a última release. Os pacotes Linux precisam da glibc 2.35 ou mais nova (Ubuntu 22.04,
Debian 12). Macs Intel: use a linha de comando (Homebrew). Checksums: `SHA256SUMS-<versão>.txt` na [release](https://github.com/davimf721/KGet/releases/latest).
Para usar o app desktop sem instalar, ou um binário único da linha de comando, veja [Binários prontos](#binários-prontos).

---

## Por que KGet?

A maioria das ferramentas de download é simples demais (clones de wget com conexão única) ou pesada demais (apps Electron). O KGet é um **motor de download nativo em Rust** que oferece:

- **Downloads turbo com múltiplas conexões** — divide arquivos em faixas paralelas de bytes (até 32× mais rápido em conexões rápidas)
- **Cobertura completa de protocolos** — HTTP/HTTPS (HTTP/2), FTP/SFTP, WebDAV, magnet links, yt-dlp e modelos de IA do Hugging Face e do Ollama em um único binário
- **Vários frontends, um motor** — app macOS nativo em SwiftUI, GUI multiplataforma egui, interface de terminal, uma CLI completa, uma extensão de navegador e um servidor MCP para agentes de IA, todos com a mesma fila de jobs (opcionalmente num daemon em segundo plano)
- **Uma biblioteca Rust reutilizável** — incorpore o motor de download no seu app com uma API builder fluente, erros tipados e canais de eventos

---

## Histórico de downloads

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../docs/downloads/history-dark.svg">
  <img src="../docs/downloads/history-light.svg" width="100%" alt="Downloads do KGet desde março de 2025: total acumulado no crates.io do KGet e do KelpsGet, o nome antigo, e downloads de cada release no GitHub">
</picture>

Agora no crates.io: [![Downloads do KGet no crates.io](https://img.shields.io/crates/d/Kget?label=KGet&color=257de0)](https://crates.io/crates/Kget)
[![Downloads do KelpsGet no crates.io](https://img.shields.io/crates/d/kelpsget?label=KelpsGet&color=f47230)](https://crates.io/crates/kelpsget)

<details>
<summary>O que é contado</summary>

- **Downloads, não pessoas:** uma pessoa pode baixar várias vezes, e espelhos e robôs também contam.
- **crates.io:** o KGet se chamava KelpsGet até maio de 2025, e cada nome tem a sua contagem lá.
  [Mês a mês](../docs/downloads/crates-io.csv).
- **GitHub:** programas baixados das [releases](https://github.com/davimf721/KGet/releases). O GitHub guarda só o total de
  cada arquivo, então não há histórico por data. Ficam de fora os checksums, os manifestos de pacotes e, a partir da
  1.9.1, os arquivos que os testes do próprio projeto baixam (a maior parte dos programas de Windows e Linux): o GitHub
  conta os testes e as pessoas juntos. [Cada release, com a contagem completa do GitHub](../docs/downloads/github-releases.csv).
- **Fora da conta:** o Homebrew compila o KGet a partir do código-fonte, que o GitHub não conta. O Scoop baixa os
  programas de Windows acima.

A imagem é atualizada toda semana.

</details>

---

## Recursos

### Protocolos de Download
| Protocolo | Flag | Notas |
|-----------|------|-------|
| HTTP / HTTPS | *(auto)* | Multi-conexão, retomável, proxy HTTP/HTTPS/SOCKS5, arquivos idênticos ao do servidor (sem descompressão) |
| FTP | `ftp://` *(auto)* ou `--ftp` | Autenticado ou anônimo, retomável (`REST`) |
| SFTP | `sftp://` *(auto)* ou `--sftp` | Senha ou chave; verificação de host-key; retomável |
| WebDAV | `--webdav` ou `webdav://` | HTTP Basic auth embutido na URL |
| Magnet / BitTorrent | *(auto-detectado)* | Cliente torrent nativo (feature `torrent-native`) |
| Metalink `.meta4` / `.metalink` | *(auto)* ou `--metalink` | Múltiplos mirrors com fallback, SHA-256/512/MD5 verificado (RFC 5854) |
| Sites de vídeo | `--ytdlp` ou *(auto-detectado)* | YouTube, Vimeo, Twitch, TikTok, Instagram… via yt-dlp |
| Streams HLS | *(auto-detectado)* | Playlists `.m3u8` via yt-dlp; `--http` salva o próprio link |
| Hugging Face | `hf://` ou `huggingface.co/…` *(auto)* | Modelos, datasets, spaces; `--include`/`--exclude`, `--revision`, `--hf-cache`; SHA-256 do LFS verificado |
| Ollama | `ollama://` *(auto)* | Baixa para o diretório de modelos do Ollama (ou arquivos comuns com `-O`); digests verificados |

### Motor de Download
- **Modo turbo** (`-a`) — conexões paralelas por faixas de bytes num motor assíncrono com work stealing, retomável
- **HTTP/2 e HTTP/3** (`--http-version`) — HTTP/2 negociado automaticamente; HTTP/3 experimental atrás de uma flag de build
- **Download em lote** (`--batch urls.txt`) — uma URL por linha, `#` = comentário, `-j/--jobs N` downloads simultâneos (padrão 4)
- **Agendamento** (`--at "HH:MM"`) — dorme até o horário local especificado
- **Limite de velocidade** (`-l <bytes/s>`) — throttle global por token-bucket
- **Headers HTTP customizados** (`-H "Nome: Valor"`) — injeta headers arbitrários
- **Auto-extração de arquivos** (`--extract`) — descompacta após o download (`.zip`, `.tar.gz`, `.7z`, …)
- **Verificação SHA-256** (`--sha256 <hash>`) — erro se não corresponder; nunca aceita arquivos corrompidos
- **Qualquer checksum** (`--checksum sha512:<hex>`) e **arquivos sidecar** (`--checksum-url …/SHA256SUMS`) — formatos GNU, BSD e só-hash
- **Content-Disposition** — usa nomes de arquivo sugeridos pelo servidor
- **Segurança de nomes de arquivo** — rejeita bytes nulos, path traversal, nomes reservados do Windows e nomes >255 bytes

### Integridade e Segurança
- **Checksums multi-algoritmo** — SHA-256, SHA-512, SHA-1, MD5, BLAKE3
- **Verificação de host-key SFTP** — checa `~/.ssh/known_hosts`; erro em caso de divergência
- **Política de retry** — tenta novamente em 408/429/5xx e erros de rede (respeita `Retry-After`); falha imediata nos demais 4xx
- **Senhas salvas** — senhas de FTP/SFTP/WebDAV/proxy e tokens do HF no chaveiro do sistema (`--save-credentials`, `--credentials`); nunca no `config.json`
- **Eventos JSONL** (`--jsonl`) — eventos versionados (`"v":1`) legíveis por máquina para todos os protocolos

### Histórico e Persistência
- **Histórico de downloads** — todo download gravado em SQLite (`history.db`, o `history.json` é migrado); busca com
  filtros, tags e `--json`
- **Regras inteligentes** — organiza em pastas, adiciona tags, pula ou cria hard links para duplicados
- **Daemon em segundo plano** — `kget daemon` + `kget queue …`: fila persistente que sobrevive a reinícios
- **REPL interativo** (`--interactive`) — todas as opções de download da CLI, lote, retry, checksums, Tab para completar, histórico persistente, Ctrl+C para pausar

### GUIs
- **App macOS nativo** — SwiftUI, sidebar `NavigationSplitView`, monitor de clipboard, drag-and-drop de URLs, sparkline de velocidade, aba de histórico, conteúdo de um ZIP antes de baixar, Share Extension, menu bar
- **GUI multiplataforma egui** (`kget-gui`, ou `kget --gui`) — design inspirado no Apple, modo escuro/claro adaptativo, navegação em sidebar, barra de progresso com shimmer
- **Interface de terminal** (`kget tui`) — fila, detalhes e histórico em tela cheia em qualquer terminal
- **Extensão de navegador** — Chrome, Edge, Brave, Firefox: envie links (ou todos os downloads) para o KGet

### Biblioteca
- **API builder fluente** — `kget::builder(url).connections(8).sha256("…").download()?`
- **Erros tipados** — enum `KgetError` com impls `From` para `reqwest::Error`, `io::Error`
- **Canal de eventos** — `.spawn()` retorna `(JoinHandle, Receiver<DownloadEvent>)`
- **API Async** — `.download_async()` / `.download_all_async()` com `--features async`
- **Download em memória** — `.download_to_bytes()` e `.download_to_reader()`
- **Batch builder** — `kget::batch([…]).concurrency(4).download_all()`

---

## Instalação

### Homebrew (macOS / Linux)

```bash
brew install davimf721/kget/kget                           # somente CLI
brew install davimf721/kget/kget --with-gui                # com interface gráfica egui
brew install davimf721/kget/kget --with-torrent            # com cliente BitTorrent nativo
brew install davimf721/kget/kget --with-gui --with-torrent # todas as features opcionais
```

### Binários prontos

Baixe a versão mais recente em [Releases](https://github.com/davimf721/KGet/releases):
- **App para macOS** — `KGet-1.11.0-macOS-Native.dmg` (app SwiftUI nativo para Apple Silicon, sem necessidade de Rust)
- **Instalador para Windows** — `KGet-1.11.0-windows-x64.msi` (app desktop, atalho no menu Iniciar, `kget` no PATH opcional)
- **Pacotes Linux** — `KGet-1.11.0-x86_64.AppImage` (qualquer distro) e `kget_1.11.0_amd64.deb` (Debian, Ubuntu); os dois precisam da glibc 2.35 ou mais nova
- **App desktop sem instalar** — `kget-1.11.0-linux-x64-gui` / `.tar.gz` (Linux x86_64), `kget-1.11.0-windows-x64-gui.exe` / `.zip` (Windows x64)
- **CLI para macOS** — `kget-1.11.0-macos-arm64` (Apple Silicon) / `kget-1.11.0-macos-x64` (Intel)
- **CLI para Linux** — `kget-1.11.0-linux-x64`, `kget-1.11.0-linux-x64-static` (musl), `kget-1.11.0-linux-arm64`
- **CLI para Windows** — `kget-1.11.0-windows-x64.exe` / `.zip`
- Confira com `SHA256SUMS-1.11.0.txt`

### Via crates.io

```bash
cargo install Kget --features gui   # com GUI egui
cargo install Kget                  # somente CLI
```

### A partir do código-fonte

```bash
# Toolchain Rust: https://rustup.rs

# Dependências Linux (Debian/Ubuntu)
sudo apt install -y libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
                    libxkbcommon-dev libssl-dev pkg-config

git clone https://github.com/davimf721/KGet.git
cd KGet
cargo build --release --features gui
./target/release/kget-gui        # ou ./target/release/kget --gui
```

---

## Uso

### Downloads básicos

```bash
# HTTP/HTTPS
kget https://example.com/arquivo.zip

# Salvar em local específico
kget -O ~/Downloads/meuarquivo.zip https://example.com/arquivo.zip

# Modo turbo — conexões paralelas, retomável
kget -a https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso

# Modo silencioso
kget -q https://example.com/arquivo.zip

# Há um KGet mais novo? (o app consulta uma vez por dia; gui.check_updates desliga)
kget --check-update

# Atualizar o KGet do jeito que ele foi instalado (--check mostra o que ele faria)
kget update
```

O `kget update` descobre como o KGet foi instalado e o atualiza desse jeito: Homebrew, Scoop e `cargo install` rodam a
própria atualização; o winget é usado quando tem o pacote, senão o `.msi` é baixado e aberto; o `.deb` é instalado com
`sudo apt-get`; um AppImage, o app do macOS (DMG para Apple Silicon) e um binário copiado à mão são trocados no lugar.
Para um binário copiado à mão, o KGet pergunta antes: `--yes` pula a pergunta e é necessário sem um terminal ou com
`--jsonl`. Todo arquivo baixado é conferido antes com o `SHA256SUMS` da versão. Uma instalação do AUR fica com o seu
helper do AUR, assim como tudo o que o `kget update` não instalou (uma compilação em `target/`, Nix, um pacote rpm, uma
instalação global do Scoop, um `kget` dentro do AppImage ou do app de outro programa): ele diz o que rodar no lugar. No
Windows, o instalador ou o gerenciador de pacotes abre na própria janela e o `kget` sai para poder ser trocado. O app do
macOS também se atualiza: procura uma versão nova uma vez por dia (Settings > General desliga) ou em KGet > Check for
Updates..., e só a baixa depois que você clica em Update. O
[app de desktop para Windows e Linux](DESKTOP.pt-BR.md#a-janela-principal) faz o mesmo pela barra de status. O
`cargo install` mantém os recursos (features do Cargo) com que o KGet foi instalado.

**Windows, instalado pelo `.msi` ou pelo winget:** o KGet não se atualiza enquanto outro `kget` ou o app da mesma
instalação estiver aberto, porque o instalador do Windows o fecharia sem perguntar e interromperia os outros programas
do terminal dele. Ele lista o que fechar, com os números dos processos (PID), e termina com erro (`update_in_use` com
`--jsonl`). Pare o daemon com `kget daemon stop` (feche antes o navegador, se a extensão estiver baixando); o app para
e inicia o daemon dele sozinho. O `winget upgrade` e um `.msi` que você mesmo abre não passam pelo KGet e continuam
fechando o que estiver aberto: feche o KGet antes.

### Protocolos

```bash
# FTP (anônimo ou autenticado)
kget --ftp ftp://ftp.gnu.org/gnu/emacs/emacs-28.2.tar.gz
kget --ftp ftp://usuario:senha@servidor/arquivo.zip

# SFTP (senha ou chave)
kget --sftp sftp://usuario:senha@servidor/caminho/arquivo.dat
kget --sftp sftp://usuario@servidor/caminho/arquivo.dat

# WebDAV (auto-detectado pelo scheme)
kget webdav://arquivos.meuservidor.com/compartilhamento/relatorio.pdf
kget webdavs://usuario:senha@nas.local/backups/db.tar.gz

# Magnet link (auto-detectado)
kget "magnet:?xt=urn:btih:HASH&dn=nomedoarquivo"

# Metalink — tenta mirrors em ordem de prioridade, verifica SHA-256
kget --metalink ubuntu-24.04.meta4
kget https://releases.ubuntu.com/ubuntu.meta4
```

### Modelos de IA (Hugging Face, Ollama)

```bash
kget hf://Qwen/Qwen2.5-0.5B-Instruct                          # repositório inteiro em ./Qwen2.5-0.5B-Instruct/
kget hf://TheBloke/Llama-2-7B-GGUF --include "*Q4_K_M.gguf"    # só os arquivos que casam
kget hf://org/repo --revision v1.0 --exclude "*fp32*" -j 8     # tag/branch/commit, 8 arquivos por vez
kget hf://datasets/org/nome/data/train.parquet                 # um arquivo de um dataset
kget hf://org/repo --hf-cache                                  # em ~/.cache/huggingface/hub para o transformers
kget ollama://llama3.2:3b                                      # em ~/.ollama/models, pronto para `ollama run`
kget ollama://llama3.2 -O ./modelos/                           # arquivos comuns
```

Repositórios restritos ou privados usam `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, o token do `hf auth login` ou um
token salvo com `kget --credentials add hf://token@huggingface.co`. Downloads de modelos interrompidos pulam os
arquivos já completos na próxima execução.

### Seleção de arquivos e seed de torrents

```bash
kget --list-files "magnet:?xt=urn:btih:HASH"                   # lista numerada de arquivos e sai
kget --select 1,3-5 "magnet:?xt=urn:btih:HASH"                 # só estes arquivos
kget --select-glob "*.mkv" ~/Downloads/serie.torrent           # só os caminhos que casam
kget --seed-ratio 1.5 --seed-time 2h "magnet:?xt=urn:btih:HASH"  # continua semeando depois
```

Seleção, `--list-files` e `--seed-time` exigem o cliente nativo (`--features torrent-native`); o backend
Transmission suporta `--select` e `--seed-ratio`. Com `--jsonl`, eventos `torrent_stats` informam peers, seeders,
velocidades, ratio e trackers.

Num link magnet, o KGet pede a lista de arquivos aos peers até quatro vezes e desiste depois de 5 minutos sem resposta.
Ele aceita peers na primeira porta livre de 6881 a 6889 (depois, em qualquer uma livre), então vários torrents rodam ao
mesmo tempo; uma porta definida na configuração é a única usada. As duas coisas são contribuição de [Zaick99](https://github.com/Zaick99).

Se um torrent não recebe nada por 15 segundos, o KGet diz por quê: nenhum peer encontrado, nenhum peer ao alcance, ou
conectado, mas esperando um peer enviar. Com `--jsonl`, o motivo é o campo `stall` de `torrent_stats`. Um peer que fica
1 minuto em silêncio é desconectado e tentado de novo mais tarde. Quando não chega nada de ninguém, o KGet também pode
refazer todas as conexões, mas só se der para achar os peers sem o tracker (pela DHT ou pelo link magnet), e nunca em
torrent privado. A maioria dos torrents tem trackers: esses recomeçam uma vez depois de 90 segundos de silêncio e,
depois disso, no máximo uma vez a cada 30 minutos, porque cada recomeço também avisa os trackers. Sem trackers, o
recomeço vem depois de 20 segundos se os peers estavam enviando, depois de 1 minuto se nunca enviaram, e então cada vez
mais raro. Um peer que só estava baixando de você também é desconectado e precisa voltar.

Dois limites do cliente embutido vêm do motor BitTorrent dele (librqbit); os dois foram diagnosticados por
[Zaick99](https://github.com/Zaick99). Ele não tem conexão criptografada (MSE/PE), então não usa peers que só aceitam
essa, e uma rede que reconhece o BitTorrent pode bloqueá-lo. E quando um peer para de enviar enquanto outros continuam,
as partes pedidas a ele podem demorar a ser pedidas de novo, e o download pode ficar mais lento que em outros clientes.
O Transmission (`KGET_TORRENT_BACKEND=transmission`) tem conexão criptografada.

Com o cliente embutido, um arquivo que você não escolheu ainda pode aparecer na pasta do download, às vezes com o
tamanho cheio: as peças de um torrent atravessam a fronteira entre arquivos, então a peça que ele divide com um arquivo
escolhido também é gravada nele. Só essa peça ocupa espaço em sistemas de arquivos com arquivos esparsos (APFS, ext4,
Btrfs, NTFS). Em exFAT, FAT32 (muitos pendrives e cartões de memória) ou HFS+ (discos externos antigos de Mac) o
arquivo ocupa o tamanho cheio, então escolha uma pasta em outro sistema de arquivos ou reserve esse espaço. Os arquivos
não escolhidos podem ser apagados quando o download e o compartilhamento terminarem: a peça dividida é necessária para
semear ou conferir o torrent de novo.

### Downloads de vídeo

```bash
# Auto-detectado pelo host da URL
kget https://www.youtube.com/watch?v=dQw4w9WgXcQ

# Flag explícita com qualidade
kget --ytdlp --quality 1080p https://vimeo.com/123456
kget --ytdlp --quality audio https://www.youtube.com/watch?v=dQw4w9WgXcQ

# Qualidades: best, 1080p, 720p, 480p, 360p, audio

# Stream HLS (.m3u8); -O é uma pasta
kget -H "Authorization: Bearer TOKEN" -O videos https://example.com/live/index.m3u8

# Salvar o próprio .m3u8, como uma lista de canais de TV ou rádio
kget --http -O canais.m3u8 https://example.com/channels.m3u8
```

Nos vídeos, `-O` é sempre uma pasta: `-O video.mp4` cria uma pasta com esse nome. O nome de um stream HLS termina com um
código curto feito a partir do link, porque muitos sites chamam todas as playlists de `index.m3u8`.

O yt-dlp usa o proxy do KGet e os cabeçalhos de `-H`. Ele envia esses cabeçalhos a todos os servidores que o vídeo usa,
exceto `Cookie`. Eles não ficam na linha de comando do yt-dlp, mas em um stream ao vivo o yt-dlp os coloca na do ffmpeg,
que outros programas do computador podem ler. Streams ao vivo só funcionam sem proxy ou com um `http://`.

O yt-dlp é procurado no `PATH` e depois em `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin` e `~/.local/bin`
(assim o app do macOS acha o do Homebrew quando é aberto pelo Dock). No Windows, depois do `PATH` a busca
é nas pastas do winget, Scoop, Chocolatey, pipx e `pip --user`. Defina `KGET_YTDLP_PATH=/caminho/do/yt-dlp` para
usar um binário específico. O ffmpeg, de que o yt-dlp precisa para juntar o vídeo e o áudio dos melhores formatos, é
procurado em `KGET_FFMPEG_PATH`, depois na pasta desse yt-dlp e depois nos mesmos lugares. Sem ele, o KGet baixa um
formato que já vem num arquivo só, que pode ter qualidade menor. O daemon e os apps procuram o ffmpeg uma vez só, então
reinicie-os depois de instalá-lo.

### Lote e agendamento

```bash
# Lote — uma URL por linha, # = comentário
kget --batch urls.txt -O ~/Downloads/

# Padrões, só com --glob: [01-10], [a-z], [1-9:2], {us,eu}; -O é um diretório
kget --glob "https://example.com/{us,eu}/part[01-20].zip" -O partes/

# Agendar para as 23h de hoje (este terminal espera até lá)
kget --at "23:00" -a https://example.com/arquivo-grande.iso

# O daemon guarda o agendamento e este terminal acompanha (Ctrl+C para de acompanhar; o job continua agendado)
kget --via-daemon --at "23:00" -a https://example.com/arquivo-grande.iso
```

### Checksums e verificação

```bash
# Verificar SHA-256 esperado
kget --sha256 abc123def456... https://example.com/arquivo.iso

# Auto-extrair após download
kget --extract https://example.com/arquivo.tar.gz

# Headers customizados
kget -H "Authorization: Bearer token123" -H "Accept: application/json" https://api.exemplo.com/exportar
```

### Busca no histórico

```bash
kget --history                    # lista os últimos 50 downloads
kget --history --status failed --domain example.com --since 7d
kget --history --type video --sort largest --history-limit 10
kget --history --search ubuntu --tag linux --until 2026-10-01
kget --history --json             # array JSON (com --jsonl: um objeto por linha)
kget --history-clear              # remove todas as entradas
kget --history-clear completed    # mantém só as falhas
kget --history-clear failed       # remove só as falhas
```

Filtros: `--status` (completed, failed, cancelled, handed_off), `--domain` (inclui subdomínios), `--type`
(video, audio, image, archive, document, disk, package ou extensões), `--protocol`, `--since`/`--until`
(`today`, `7d`, `12h`, `AAAA-MM-DD`; UTC), `--search`, `--tag`; `--sort newest|oldest|largest|smallest|name|fastest`,
`--history-limit`, `--history-offset`. O comando `history` do REPL aceita os mesmos filtros.

### Regras inteligentes, tags e duplicados

```bash
kget --rules add name=ISOs ext=iso domain=ubuntu.com,debian.org folder="ISOs/{domain}" tags=linux
kget --rules add name=Avisar ext=iso 'run=/usr/local/bin/notify --file {path}'   # um comando depois de cada download
kget --rules test https://releases.ubuntu.com/24.04/ubuntu.iso   # qual regra casa e para onde iria
kget --rules enable                     # organiza todo download (ou --organize para uma execução)
kget --rules enable builtins            # usa também as pastas embutidas Videos/Music/Images/…
kget --rules list                       # também: remove <nome>, disable [nome]
kget --rules suggest                    # regras sugeridas pelo histórico (--ai consulta o Claude, --apply adiciona)
kget --tag trabalho --tag q4 https://example.com/relatorio.pdf
kget --duplicates skip https://example.com/arquivo.zip   # já baixado? skip | ask | download | link
kget --dedupe https://example.com/copia.iso              # conteúdo idêntico já salvo? cria hard link
```

As regras ficam no `config.json` e são testadas em ordem (a primeira que casar vence). Elas casam por domínio,
regex/glob da URL, extensão, categoria, tipo MIME, tamanho ou protocolo, e podem definir pasta (`{category}`,
`{domain}`, `{ext}`, `{protocol}`, `{date:%Y-%m}`), tags, conexões, limite de velocidade, extração ou checksum
obrigatório. `-O` sempre vence a pasta da regra. `--rules suggest --ai` exige `ANTHROPIC_API_KEY` e envia só
contagens agregadas, depois da sua confirmação. Sem `--duplicates`, o KGet pergunta no terminal e baixa de novo
nos outros casos.

A ação `run` de uma regra (`"run": ["programa", "arg", ...]` no `config.json`) roda um comando quando o arquivo já
está no lugar, trocando `{path}`, `{name}`, `{url}` (sem usuário e senha, e com `***` nos
[segredos](#segredos-em-links)) e `{size}` nos argumentos. Roda sem shell, sem stdin e com tempo limite
(`run_timeout`, 600 segundos por padrão), para um arquivo que o job salvou: não para um download que falhou nem para
um arquivo mantido pelo `--no-clobber`. Um código de saída diferente de zero é um aviso (e um evento `rule_command` no
`--jsonl`, e uma linha no log do daemon); o download continua bem-sucedido. Só o `config.json` define o comando: jobs
enviados pelo servidor MCP, pela extensão do navegador ou pelo daemon não podem. No Windows, um `.bat` ou `.cmd` roda
pelo `cmd.exe`; aponte para um `.exe` para evitar isso. O comando roda na pasta do arquivo. O `{name}` vem do servidor
e pode começar com `-`, que um programa pode tomar por opção: prefira o `{path}`, que é absoluto.

### Senhas salvas (chaveiro)

```bash
kget --save-credentials sftp://alice@servidor/backups/db.tar.gz   # pergunta uma vez e salva no chaveiro
kget sftp://alice@servidor/backups/db.tar.gz                      # na próxima vez: sem pergunta
kget --credentials add ftp://bob@files.example.com                # salvar antecipadamente
kget --credentials list                                           # só os alvos, nunca as senhas
kget --credentials delete ftp://bob@files.example.com
kget --credentials status                                         # qual chaveiro está em uso
```

As senhas vão para as Chaves do macOS, o Gerenciador de Credenciais do Windows ou o Secret Service (Linux/BSD).
Os alvos são `esquema://usuario@host[:porta]` (sftp, ftp, webdav, webdavs ou uma URL de proxy),
`ssh-key:///caminho/da/chave` para a frase da chave, ou `hf://token@huggingface.co`. `--save-config` também guarda
ali a senha do proxy. Defina `KGET_KEYCHAIN=off` para desativar.

### Segredos em links

Alguns links levam um segredo depois do `?`: `?token=...`, `?key=...`, `?password=...`, `?X-Amz-Signature=...`. Quem tem
o link consegue baixar o arquivo, então o KGet mostra e grava `***` no lugar do segredo: em mensagens, eventos
`--jsonl`, logs, títulos, no histórico e nos comandos digitados no modo interativo. O download em si usa o link
inteiro.

**Um link guardado sem o segredo não pode ser baixado de novo pelo histórico.** O KGet avisa (código de erro
`link_secret_removed`) em vez de tentar um link que não funciona: copie o link do site outra vez. Um download que não
terminou, ou um que o daemon ainda tem na memória, mantém o link inteiro e continua normalmente. A fila do daemon
(`jobs.db`) e a lista de downloads não terminados do app (`gui-downloads.json`) guardam o link em disco até o download
terminar; só o seu usuário pode ler esses arquivos.

**Atualizar do KGet 1.9 ou anterior limpa os links já guardados.** Na primeira vez que o KGet 1.10 ou mais novo abre o histórico,
ele remove os segredos dos links antigos no `history.db`, no que sobrou do `history.json` (`history.json.bak`,
`history.json.corrupt`), nos downloads concluídos e no log do daemon, e nos comandos digitados no modo interativo
(`repl_history.txt`). **Os downloads que falharam ou foram cancelados também são limpos**, se estiverem só no
histórico: para tentar de novo, copie o link do site. Só o que ainda está em uma fila mantém o link. **Isso não tem
volta**, e não fica cópia, porque a cópia teria os segredos. O KGet avisa uma vez quantos links limpou.

Para manter os links inteiros, desligue a opção **antes de atualizar**. O KGet 1.9 não tem um comando para isso:

1. Feche o KGet e pare o daemon (`kget daemon stop`).
2. Abra o `config.json` (crie se não existir) e coloque `"privacy": {"hide_link_secrets": false}` nele:
   - macOS: `~/Library/Application Support/kget/config.json`
   - Linux: `~/.config/kget/config.json`
   - Windows: `%APPDATA%\kget\config.json`

   ```json
   {
     "privacy": {"hide_link_secrets": false}
   }
   ```

   Se o arquivo já tiver configurações, acrescente só a linha `"privacy"` dentro das chaves de fora, com uma vírgula
   entre ela e a próxima configuração. Copie os nomes exatamente. Se o KGet achar um nome parecido, ou este no lugar
   errado, não limpa nada até você corrigir, e o `kget config privacy` avisa.
3. Atualize logo em seguida, sem usar o KGet 1.9 de novo: ele não conhece essa opção, e o `--save-config` ou o
   `config set` do modo interativo regravam o arquivo sem ela.

Com o KGet 1.10 ou mais novo instalado:

```bash
kget config set privacy.hide_link_secrets false   # guarda os links inteiros daqui em diante
kget config set privacy.hide_link_secrets true    # volta a esconder; limpa também os guardados nesse meio-tempo
kget config privacy                               # a opção e quantos links antigos foram limpos
```

Usuário e senha antes do host (`https://usuario:senha@host/`) nunca são mostrados nem ficam no histórico, com qualquer
valor da opção. O segredo é reconhecido pelo nome do parâmetro: um que esteja no caminho do link, ou num parâmetro com
nome incomum, não é escondido. Um link dentro de um parâmetro também é examinado, mas não um sem `/` ou codificado duas
vezes. Um `key` que é nome de arquivo (`key=pub/a.iso`) continua. Um histórico danificado que o KGet separou
(`history.db.corrupt`) não é limpo.

### HTTP/2 e HTTP/3

```bash
kget -a https://example.com/grande.iso                       # auto: HTTP/2 via ALPN quando oferecido, senão HTTP/1.1
kget -a --http-version 1.1 https://example.com/grande.iso    # nunca HTTP/2
kget -a --http-version 2 http://h2c.example.com/grande.iso   # HTTP/2 com conhecimento prévio (também sem TLS)
```

Defina um padrão com `optimization.http_version` no `config.json`. `--http-version 3` (QUIC) é experimental e exige
`RUSTFLAGS="--cfg reqwest_unstable" cargo build --release --features http3`; os outros builds o rejeitam com uma
mensagem clara. Downloads Metalink buscam chunks de todos os mirrors ao mesmo tempo e descartam os que falham.

### Daemon e fila

```bash
kget daemon                          # inicia o daemon em segundo plano (--foreground para ficar em primeiro plano)
kget queue add -a https://example.com/grande.iso --wait   # enfileira um download e acompanha
kget queue add --glob "https://example.com/parte[01-20].zip"   # um job por URL do padrão
kget queue add https://example.com/grande.iso --at "03:00"   # começa às 03:00, mesmo com o terminal fechado
kget queue throttle on --limit 500K   # rede limitada: limita a fila inteira (--pause pausa; off volta aos perfis)
kget queue when-done shutdown        # desliga quando a fila terminar (sleep, command "<cmd>", off, cancel; --always)
kget queue list                      # também: status <id>, pause, resume, cancel, rm, watch [ids]
kget https://example.com/arquivo.zip --via-daemon         # qualquer download pelo daemon (Ctrl+C o deixa rodando)
kget daemon status                   # código de saída 3 se não estiver rodando
kget daemon stop                     # jobs não terminados continuam no próximo início
kget daemon reload                   # relê o config.json (regras, banda); o `kget --rules add/remove/...` já faz isso
```

O daemon mantém uma fila persistente (`jobs.db`), roda `daemon.max_concurrent` jobs por vez (`-j`) e salva em
`daemon.download_dir` (padrão `~/Downloads`); os clientes não podem gravar fora dele, a menos que
`daemon.allow_outside_download_dir` esteja ativo. Ele escuta num socket Unix `0600` (TCP de loopback com token no
Windows). Veja [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md#daemon-and-mcp) para o protocolo e o modelo de segurança.

Um job da fila nunca grava por cima de um arquivo que não mandaram substituir, nem de um que outro programa cria
enquanto ele termina: o download ganha um nome livre, como `arquivo (1).iso`. Em discos que não renomeiam num passo só
(exFAT e FAT32 no macOS), resta um caso: outro programa que grave por cima do nome final no último instante perde o
arquivo dele.

### Uso por agentes de IA (MCP)

```bash
claude mcp add kget -- kget mcp                           # Claude Code
claude mcp add kget -- kget mcp --root ~/Downloads/agente # restringe o agente a uma pasta
```

`kget mcp` fala o Model Context Protocol em stdin/stdout. Ferramentas: `download`, `download_status`,
`list_downloads`, `cancel_download`, `pause_download`, `resume_download`, `search_history`, `verify_checksum`,
`preview_zip`, `get_config`. Toda gravação (e todo arquivo lido por `verify_checksum` ou `preview_zip`) fica dentro de `--root` (padrão: o diretório
de downloads do daemon). Usa o daemon em execução, então os downloads sobrevivem à sessão do agente
(`--start-daemon` inicia um; `--no-daemon` mantém tudo no próprio processo).

### App de desktop (Linux e Windows)

O `kget-gui` é uma janela para o mesmo motor: adicione links colando, arrastando ou copiando, agende, acompanhe em
cards e veja o histórico, as regras e as configurações. Ele faz login em servidores FTP, SFTP, WebDAV e HTTP (com o
keychain do sistema), lista de novo os downloads inacabados depois de reiniciar e usa o daemon quando ele está
rodando. Instale pelo `.msi` do Windows, pelo `.deb` ou AppImage do Linux, ou pelos executáveis `-gui` simples do
release. O [guia do app de desktop](DESKTOP.pt-BR.md) explica cada parte dele.

| Escuro | Claro |
|---|---|
| ![O app de desktop com downloads em andamento, tema escuro](../docs/images/desktop-main-dark.png) | ![A mesma janela no tema claro](../docs/images/desktop-main-light.png) |

### Interface de terminal

```bash
kget tui            # usa o daemon se estiver rodando, senão baixa neste processo
kget tui --daemon   # inicia/usa o daemon: os downloads continuam depois de sair
kget tui --local    # sempre no próprio processo
```

Teclas: `a` adiciona URL, `p`/Espaço pausa ou retoma, `c` cancela, `r` tenta de novo, `d` remove, `o` abre,
`1`/`2` fila ou histórico, `/` busca no histórico, `f` filtra por status, `?` ajuda, `q` sai. Incluída nos builds
padrão (feature `tui`).

Um padrão como `https://example.com/f[01-10].zip` ou `{a,b}.zip` (veja `--glob`) pede confirmação antes de adicionar
todos os links; `t` adiciona o texto como um link só. `z` lista os arquivos dentro do ZIP selecionado sem baixá-lo, e
Tab faz o mesmo com o link que está sendo digitado.

### Extensão de navegador

```bash
kget native-host install                    # registra em todos os navegadores instalados
kget native-host install --browser firefox  # ou chrome, chromium, edge, brave
kget native-host uninstall
```

Depois carregue `browser-extension/` como extensão sem empacotamento (Chrome, Edge, Brave, Chromium) ou como
complemento temporário (Firefox 128+). Ela adiciona "Download with KGet" ao menu de contexto, um popup com progresso
ao vivo e, opcionalmente, interceptação dos downloads do navegador e detecção de mídia. Os downloads passam pelo daemon (iniciado
automaticamente). Veja [browser-extension/README.md](../browser-extension/README.md).

### REPL Interativo

```bash
kget --interactive
```

```
kget> https://example.com/arquivo.zip       # colar uma URL já baixa
kget> cd ~/Downloads                        # pasta onde esta sessão salva os arquivos
kget> set turbo on                          # padrões da sessão: turbo, quality, retries, timeout
kget> download -a -o "ubuntu.iso" --checksum-url https://host/SHA256SUMS https://releases.ubuntu.com/...
kget> download -l 1048576 -p socks5://127.0.0.1:1080 https://example.com/grande.iso   # só neste download
kget> download --ytdlp --quality 720p https://youtube.com/watch?v=...
kget> batch urls.txt -j 8                   # downloads em paralelo a partir de um arquivo
kget> info https://example.com/arquivo.zip  # tamanho, tipo, retomável? (sem baixar)
kget> history failed                        # também: history 20 | completed | search <texto> | clear
kget> retry 2                               # refaz uma entrada; continua o .part
kget> open last                             # também: reveal, extract, checksum, verify
kget> config set connections 8              # salvo no config.json (config show | path | reset)
kget> doctor
kget> help download
```

Tab completa comandos, flags, chaves de config e caminhos; ↑/↓ navegam pelos comandos anteriores
(salvos entre sessões). Ctrl+C para o download em andamento e mantém os dados parciais — `retry last` continua.

### Eventos JSONL (para scripts e agentes)

```bash
kget --jsonl -a https://example.com/arquivo.iso | jq -c 'select(.event=="progress") | .percent'
```

Cada linha é um objeto JSON com `"v": 1` e um campo `event` (`rule`, `started`, `progress`, `status`,
`files`, `file_progress`, `torrent_stats`, `phase`, `verified`, `duplicate`, `saved`, `completed`, `error`). O evento `phase` indica
verificação (`{"event":"phase","phase":"verifying","algorithm":"sha256"}`) ou extração
(`{"event":"phase","phase":"extracting"}`). Use os campos estruturados, nunca o texto de `status`.
Novos eventos e campos não mudam `"v"`; ignore os que não conhecer. Com `--via-daemon`, os eventos do download
vêm do daemon no mesmo formato, e mais dois identificam o job: `queued` (primeira linha, com `job_id` e
`scheduled_at`) e `detached` (última linha quando Ctrl+C solta o job, com `job_id`, `state` e `scheduled_at`).
Veja o formato completo no
[README em inglês](../README.md#jsonl-events-for-scripts-and-agents).

### Todas as flags CLI

Rode `kget --help` para a lista completa.

| Flag | Descrição |
|------|-----------|
| `-a, --advanced` | Modo turbo — conexões paralelas, retomável |
| `--http-version <v>` | Versão HTTP do turbo: `auto` (HTTP/2 via ALPN), `1.1`, `2`, `3` (exige build `http3`); config: `optimization.http_version` |
| `-O, --output <caminho>` | Arquivo ou pasta de saída |
| `-q, --quiet` | Saída mínima |
| `-c, --continue` | Continua um download parcial (`<arquivo>.part`) |
| `--no-clobber` | Pula o download se o arquivo já existir |
| `--retries <n>` | Tentativas por requisição (padrão 3) |
| `--timeout <s>` | Timeout de conexão / por leitura (padrão 60) |
| `-p, --proxy <url>` | Proxy HTTP, HTTPS ou SOCKS5 |
| `--proxy-user`, `--proxy-pass` | Credenciais do proxy (a senha nunca vai para o `config.json`) |
| `--proxy-type <t>` | `http`, `https`, `socks5` (deduzido da URL do proxy se omitido) |
| `-l, --limit <bytes/s>` | Limite de velocidade em bytes por segundo (`0` = ilimitado) |
| `--save-config` | Grava as flags de proxy/limite/torrent no `config.json` (senha do proxy → chaveiro) |
| `--save-credentials` | Salva no chaveiro as senhas usadas por este download |
| `--credentials <ação> [alvo]` | `list`, `status`, `add <alvo>`, `delete <alvo>` |
| `-H, --header "Nome: Valor"` | Header HTTP extra (repetível) |
| `--no-auto-referer` | Não envia a origem da URL como `Referer` nos downloads HTTP e no `--preview-zip`; config: `optimization.auto_referer` |
| `--sha256 <hash>` | Verificar SHA-256 após download |
| `--checksum <alg:hex>` | Verificar com sha256, sha512, sha1, md5 ou blake3 |
| `--checksum-url <url>` | Verificar contra um arquivo de checksums (GNU, BSD ou só hash) |
| `--extract` | Auto-extrair arquivos após download |
| `--at "HH:MM"` | Agendar download para horário local específico |
| `--batch <arquivo\|->` | Baixar todas as URLs de um arquivo (ou stdin) |
| `--glob` | Expande `[01-10]`, `[a-z]`, `[1-9:2]`, `{us,eu}` em URLs http/https/ftp/sftp (no máximo 10000; `\[` é literal; `-O` passa a ser um diretório) |
| `-j, --jobs <n>` | Downloads simultâneos no modo lote; arquivos por vez em `hf://`/`ollama://` (padrão 4) |
| `--include`, `--exclude <glob>` | `hf://`: só / pula arquivos que casam (repetível) |
| `--revision <rev>` | `hf://`: branch, tag ou commit |
| `--hf-cache` | `hf://`: grava no cache do hub do Hugging Face |
| `-t, --torrent` | Força torrent |
| `--list-files` | Torrent: lista numerada de arquivos e sai (`torrent-native`) |
| `--remux <formato>` | Copia um arquivo de mídia local para outro contêiner com ffmpeg, sem recodificar, mantendo todas as faixas de vídeo, áudio e legenda; faixas de dados, como o timecode de câmeras, ficam de fora (`-O` define a saída e deve terminar no mesmo formato; `--no-clobber` preserva uma existente). Uma faixa que o novo contêiner não aceita faz o ffmpeg falhar: um MKV com legenda SRT não vira MP4, e o erro sugere `mkv` |
| `--expand-url` | Mostra as URLs que um padrão do `--glob` representa, sem baixar (com `--jsonl`, um evento `url_list` que também traz o caminho de cada arquivo). O usuário e a senha da URL aparecem: não guarde a saída em logs |
| `--preview-zip` | Lista os arquivos de um ZIP remoto ou local sem baixá-lo (exige `Range` HTTP para arquivos acima de 8 MiB; respeita `-H`, proxy e `--timeout`; com `--jsonl`, um evento `zip_preview`) |
| `--select <lista>`, `--select-glob <padrão>` | Torrent: baixa só alguns arquivos (repetível) |
| `--seed-ratio <r>`, `--seed-time <d>` | Torrent: continua semeando até um ratio / por um tempo (`30m`, `2h`) |
| `--torrent-stall-timeout <d>` | Torrent: desiste (erro `torrent_stalled`, o que foi baixado fica) depois desse tempo sem receber nenhum dado (`30m`, `2h`; `0` espera para sempre). Padrão: 10 minutos sem nada baixado, 60 com algum dado. `kget queue add` e `--via-daemon` também aceitam a opção, para aquele job. `KGET_TORRENT_STALL_TIMEOUT=<duração>` vale para todo download, também no serviço e nos apps; nos dois, número sem unidade vale minutos. `"stall_timeout_secs"` (segundos) na seção `torrent` do `config.json` faz o mesmo e fica salvo com as configurações. A opção vem primeiro, depois a variável, depois a configuração |
| `--max-peers`, `--max-seeds`, `--torrent-port`, `--no-dht` | Ajustes do cliente torrent; `--max-peers` vale por torrent (padrão: 128). `--save-config` salva o valor em `peer_limit`, que vence um `max_peers` editado à mão |
| `--organize`, `--no-organize` | Aplica (ou ignora) as regras inteligentes neste download |
| `--rules <ação> …` | `list`, `test <url>`, `add chave=valor…`, `remove <nome>`, `enable\|disable [nome\|builtins]`, `suggest` (`--ai`, `--apply`) |
| `--tag <tag>` | Tag gravada no histórico (repetível); com `--history`: filtra por tag |
| `--duplicates <política>` | Já baixado: `skip`, `ask`, `download`, `link` |
| `--dedupe` | Cria hard link para conteúdo idêntico já presente no histórico |
| `--via-daemon` | Roda o download pelo daemon em segundo plano (com `--glob`, um job por URL) |
| `--doctor` | Imprime diagnósticos e sai |
| `--check-update` | Diz se há uma versão nova do KGet (consulta o GitHub, no máximo 3 s; com `--jsonl`, um evento `update`) |
| `update [--check] [--yes]` | Atualiza o KGet do jeito que ele foi instalado (Homebrew, Scoop, winget/.msi, cargo, .deb, AppImage, app do macOS ou binário solto), conferindo o SHA256 de cada arquivo; `--check` só mostra os passos; `--yes` troca um binário solto sem perguntar (obrigatório sem terminal ou com `--jsonl`) |
| `--ftp`, `--sftp`, `--webdav` | Força FTP / SFTP / WebDAV |
| `--ytdlp` | Rotear pelo yt-dlp (auto-detectado para sites de vídeo e links `.m3u8`) |
| `--http` | Baixar o próprio link como arquivo, sem o yt-dlp (uma lista de canais `.m3u8`, por exemplo) |
| `--quality <q>` | Qualidade yt-dlp: `best`, `1080p`, `720p`, `480p`, `360p`, `audio` |
| `--metalink` | Baixar de manifesto Metalink |
| `--history` | Exibir histórico (filtros: `--status`, `--domain`, `--type`, `--protocol`, `--since`, `--until`, `--search`, `--tag`, `--sort`, `--history-limit`, `--history-offset`, `--json`) |
| `--history-clear [completed\|failed]` | Limpar histórico |
| `--jsonl` | Emitir eventos JSON Lines para stdout |
| `--gui` | Abrir interface gráfica egui |
| `-i, --interactive` | Modo REPL interativo |

| Subcomando | Descrição |
|------------|-----------|
| `kget daemon [--foreground] [status\|stop]` | Daemon de downloads em segundo plano |
| `kget config set CHAVE VALOR [--json]` | Grava `daemon.download_dir`, `ytdlp_path`, `bandwidth.limit` (a fila toda), `optimization.auto_referer` ou `privacy.hide_link_secrets` (`true` ou `false`) no `config.json` e avisa o daemon em execução |
| `kget config privacy [--seen QUANTOS] [--json]` | Se os [segredos em links](#segredos-em-links) são escondidos, e quantos links antigos perderam o seu |
| `kget queue add\|list\|status\|cancel\|pause\|resume\|rm\|watch` | Gerencia a fila do daemon |
| `kget mcp [--root DIR]` | Servidor MCP para agentes de IA (stdio) |
| `kget tui [--daemon\|--local]` | Interface de terminal |
| `kget native-host install\|uninstall` | Registra o host nativo da extensão de navegador |

---

## Uso como Biblioteca

O KGet também é uma biblioteca Rust reutilizável. Adicione ao seu projeto:

```toml
[dependencies]
Kget = "1.11.0"
```

### API Builder (recomendada)

```rust
use kget::KgetError;

// Download simples
kget::builder("https://example.com/arquivo.zip")
    .output("./downloads/")
    .connections(8)
    .sha256("abc123...")
    .download()?;

// Lote paralelo com canal de eventos
let results = kget::batch([
    "https://mirror1.example.com/arquivo.iso",
    "https://mirror2.example.com/outro.tar.gz",
])
.concurrency(4)
.output_dir("./downloads/")
.download_all();

// Canal de eventos
let (handle, rx) = kget::builder("https://example.com/grande.iso")
    .connections(4)
    .spawn();

for event in rx {
    match event {
        kget::DownloadEvent::Progress { percent, .. } => print!("\r{:.1}%", percent),
        kget::DownloadEvent::Completed { path, .. } => println!("\nSalvo em {}", path),
        kget::DownloadEvent::Error(e) => eprintln!("Erro: {}", e),
        _ => {}
    }
}
handle.join().ok();
```

Além do builder, a biblioteca expõe a mesma fila de jobs usada pelo daemon e pelas GUIs (`kget::JobManager`),
o despachante compartilhado (`kget::runner`), a busca no histórico (`kget::queue::HistoryQuery`), o chaveiro
(`kget::credentials`), downloads do Hugging Face/Ollama (`kget::hf`, `kget::ollama`) e um cliente do daemon.
Veja [LIB.pt-br.md](LIB.pt-br.md) e o [LIB.md em inglês](../LIB.md) (mais atualizado) para a referência completa.

---

## Build

```bash
# Somente CLI (sem GUI)
cargo build --release

# Com GUI egui (Linux/Windows/macOS)
cargo build --release --features gui

# Com cliente torrent nativo
cargo build --release --features torrent-native

# CLI mínima (sem chaveiro, sem interface de terminal)
cargo build --release --no-default-features

# HTTP/3 experimental (QUIC)
RUSTFLAGS="--cfg reqwest_unstable" cargo build --release --features http3

# App macOS nativo + DMG (requer Xcode)
./build-native-macos.sh
```

Os binários de Linux e Windows são compilados no GitHub Actions; veja o [CONTRIBUTING](CONTRIBUTING.pt-BR.md#publicar-uma-versão-mantenedores).

### Features

| Flag | Padrão | Adiciona |
|------|--------|----------|
| `keychain` | Sim | Senhas salvas no chaveiro do sistema (Rust puro) |
| `tui` | Sim | Interface de terminal `kget tui` (ratatui, Rust puro) |
| `gui` | | GUI egui, `torrent-native`, notificações |
| `torrent-native` | | Cliente BitTorrent embutido (librqbit): seleção de arquivos, seed, estatísticas do swarm |
| `torrent-transmission` | | Cliente RPC do Transmission |
| `http3` | | HTTP/3 experimental; exige `RUSTFLAGS="--cfg reqwest_unstable"` |
| `async` | | Helpers `download_async()` / `download_all_async()` do builder |

## Testes

```bash
cargo test
cargo test --lib --test unit_tests
cargo test --test mock_server_tests
cargo test --test robustness_tests  # disco cheio, cancelar no meio do chunk, arquivo que muda, Range ignorado
cargo test --test daemon_tests --test mcp_tests --test native_host_tests
cargo test -p kget-ffi              # testes do engine UniFFI
node --test browser-extension/tests/
cargo fuzz run url                  # fuzzing (cargo-fuzz, nightly; veja fuzz/)
./run-tests.sh
```

---

## Suporte a Plataformas

| Plataforma | CLI / TUI / daemon | GUI egui | App Nativo | Extensão de navegador |
|------------|--------------------|----------|------------|-----------------------|
| macOS | Sim | Sim | SwiftUI DMG | Navegadores Chromium, Firefox |
| Linux | Sim | Sim | — | Navegadores Chromium, Firefox |
| Windows | Sim | Sim | — | Navegadores Chromium, Firefox |

---

## Links

- [Changelog](../CHANGELOG.md)
- [Referência da Biblioteca (LIB.pt-br.md)](LIB.pt-br.md)
- [Arquitetura](../docs/ARCHITECTURE.md)
- [crates.io](https://crates.io/crates/Kget)
- [Contribuindo](../CONTRIBUTING.md)
- [Política de privacidade (em inglês)](../PRIVACY.md)

## Comunidade

- [Dev.to](https://dev.to/davimf7221/kelpsget-v014-modern-download-manager-in-rust-4b9f)
- [r/rust](https://www.reddit.com/r/rust/comments/1kt69vh/after_5_months_of_development_i_finally_released/)
- [PitchHut](https://www.pitchhut.com/project/kelpsget)

## Contribuidores

Obrigado a todos que já contribuíram com o KGet, entre eles [Zaick99](https://github.com/Zaick99),
[yehia2amer](https://github.com/yehia2amer) e [gladson](https://github.com/gladson). O [CONTRIBUTORS.md](../CONTRIBUTORS.md) mostra o que cada pessoa trouxe.

## Licença

MIT — veja [LICENSE](../LICENSE)
