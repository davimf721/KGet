# App de desktop do KGet (Linux e Windows)

[English](../docs/DESKTOP.md) | **Português (Brasil)** | [Español](DESKTOP.es.md)

O app de desktop é uma janela para o motor de download do KGet: os mesmos protocolos, histórico, regras e
configurações da linha de comando `kget`, com a qual ele divide o `config.json` e o `history.db`. Ele roda no Linux e
no Windows. No macOS, use o app nativo (`KGet-<versão>-macOS-Native.dmg`).

O app está em inglês; os nomes de botões e campos aparecem aqui como na tela.

![A janela principal: a barra lateral, o campo de URL e os cards de download](../docs/images/desktop-main-light.png)

- [Instalação](#instalação)
- [A janela principal](#a-janela-principal)
- [Adicionar um download](#adicionar-um-download)
- [Os cards de download](#os-cards-de-download)
- [Agendamento e banda](#agendamento-e-banda)
- [Bandeja e notificações](#bandeja-e-notificações)
- [Histórico](#histórico)
- [Torrents](#torrents)
- [Regras e tags](#regras-e-tags)
- [Settings](#settings)
- [Login em servidores FTP, SFTP, WebDAV e HTTP](#login-em-servidores-ftp-sftp-webdav-e-http)
- [Downloads inacabados depois de reiniciar](#downloads-inacabados-depois-de-reiniciar)
- [Usar o app com o daemon](#usar-o-app-com-o-daemon)
- [Quando a fila terminar](#quando-a-fila-terminar)
- [Links kget://](#links-kget)
- [Limites conhecidos](#limites-conhecidos)

## Instalação

Cada versão na [página de Releases](https://github.com/davimf721/KGet/releases) traz estes arquivos do app
(`<versão>` é o número da versão):

| Sistema | Arquivo | O que faz |
|---------|---------|-----------|
| Windows | `KGet-<versão>-windows-x64.msi` | Instalador: o app (`kget-gui.exe`) e o comando `kget`, um atalho no menu Iniciar, o tratamento dos links `kget://` e, se quiser, o `kget` no PATH |
| Windows | `kget-<versão>-windows-x64-gui.exe` (ou `.zip`) | Só o app, sem instalar nada |
| Linux (Debian, Ubuntu) | `kget_<versão>_amd64.deb` | Os dois programas, a entrada no menu e o tratamento dos links `kget://`: `sudo apt install ./kget_<versão>_amd64.deb` |
| Linux (qualquer) | `KGet-<versão>-x86_64.AppImage` | O app num arquivo só: dê `chmod +x` e rode |
| Linux (qualquer) | `kget-<versão>-linux-x64-gui` (ou `.tar.gz`) | Só o app, como executável simples |

No Windows, os gerenciadores de pacotes também instalam o app:

- **Scoop:** `scoop bucket add kget https://github.com/davimf721/scoop-kget` e depois `scoop install kget`. Instala
  o `kget` e o app (menu Iniciar, em Scoop Apps), mas não registra os links `kget://`.
- **winget:** `winget install davimf721.KGet` instala o `.msi`, com os links `kget://`. O pacote está em revisão
  ([winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773)) e só fica disponível depois de
  aprovado.

O executável é o `kget-gui`. Um `kget` compilado a partir do código-fonte com `--features gui` abre a mesma janela
com `kget --gui`. `kget-gui --doctor` mostra a versão, o sistema, a pasta de configuração e as ferramentas auxiliares
encontradas, como o `kget --doctor`.

No Linux, o `.deb` recomenda `zenity` e `xdg-desktop-portal` (usados pelo seletor de pasta e pelas janelas de erro)
e `xdg-utils` (para abrir arquivos e pastas).

## A janela principal

<img src="../docs/images/desktop-sidebar.png" alt="A barra lateral: os filtros com as contagens, Rules &amp; Tags, Settings e o estado da fila" width="180">

A barra lateral, à esquerda, tem:

- **Library**: All Downloads, Active, Completed e Failed, cada um com a contagem. Filtram os cards de download,
  inclusive os [guardados da sessão anterior](#downloads-inacabados-depois-de-reiniciar) e os jobs do daemon. Active
  também conta os downloads na fila e pausados; Failed também conta os cancelados.
  **History** é o [histórico](#histórico) de todos os downloads que o KGet registrou, pelo app ou
  pela linha de comando.
- **Organize**: [Rules & Tags](#regras-e-tags) e [Settings](#settings).
- Embaixo: onde os downloads rodam ("Downloads run in this app" ou "Downloads run in the daemon"), o limite de
  velocidade em vigor (veja [Agendamento e banda](#agendamento-e-banda)), a chave **Metered network**, com o
  daemon [o que acontece quando a fila terminar](#quando-a-fila-terminar), **Suggest copied links** e o botão de
  tema Light/Dark.

A barra de status, no rodapé, conta os downloads em andamento, na fila e concluídos. Depois que um download termina,
ela também tem **Clear Completed**, que tira da lista todos os cards terminados: concluídos, com falha e cancelados (o
histórico os mantém).

Quando sai um KGet mais novo, a barra de status também mostra um aviso, "KGet 1.10.0 is available", com dois botões:

- **Update** baixa a versão nova e a confere enquanto você continua usando o KGet; **Cancel** não deixa nada para trás.
  Depois, **Restart to Update** fecha o KGet, põe a versão nova no lugar e o abre de novo. O Windows ou o Linux pode
  pedir permissão ou a sua senha. Os downloads que rodam no app param, e **Resume** os continua; um daemon é iniciado
  de novo com a fila dele. Se a atualização falhar, a versão antiga abre e diz o motivo. Quando a atualização vem de
  outro lugar, como o AUR ou o `cargo install`, o botão é **How to Update** e mostra o comando.
  Instalado pelo `.msi` do Windows ou pelo winget, o KGet não se atualiza enquanto outro `kget` da mesma instalação
  estiver aberto, e a janela lista o que fechar. A extensão do navegador mantém um aberto: feche o navegador para
  atualizar.
- **×** esconde o aviso até o próximo início.

O texto do aviso é um link para a página da versão, com as novidades. Nada é baixado antes de você clicar em
**Update**. O app pergunta ao GitHub no máximo uma vez por dia, pelo proxy de [Settings](#settings), e lembra a resposta
no `update-check.json` da pasta de configuração. **Updates**, em Settings, desliga a consulta (`gui.check_updates`); o
`kget --check-update` pergunta pela linha de comando.

O KGet abre uma vez só: abrir de novo (ou abrir um link `kget://`, ou um arquivo que você abre com ele) traz a janela
aberta para a frente, mostra a aba Downloads e põe o link no campo de URL.

## Adicionar um download

Ponha um link no campo de URL, no alto, e aperte **Download** (ou Enter). O campo aceita links `http://`,
`https://`, `ftp://`, `sftp://`, `webdav://`, `webdavs://` e `magnet:`, páginas de vídeo, modelos do Hugging Face e do
Ollama (`hf://`, `ollama://`) e o caminho de um arquivo `.torrent` ou Metalink. As páginas de vídeo precisam do
[yt-dlp](https://github.com/yt-dlp/yt-dlp) instalado (o `.deb` só o sugere).

Outras formas de preencher o campo:

- **Paste**, ao lado do campo, põe o texto que estiver na área de transferência.
- Ctrl+V, quando nenhum campo de texto está em foco, pega um link `http(s)://`, `ftp://`, `sftp://`,
  `webdav(s)://` ou `magnet:?`.
- Arrastar para a janela um arquivo `.torrent`, `.meta4` ou `.metalink`: o caminho dele vai para o campo. Qualquer
  outro arquivo de texto de até 64 KiB é lido em busca do primeiro desses links (um atalho `.url` do Windows,
  `.desktop` do Linux ou `.webloc` do macOS, uma lista simples).
- **Suggest copied links** (barra lateral): com o app aberto, um link `http(s)://`, `ftp://`, `sftp://`,
  `webdav(s)://` ou `magnet:?` copiado em qualquer lugar mostra a barra "Link copied to the clipboard" com um botão
  **Download**. A escolha fica salva no `config.json` (`gui.clipboard_monitor`).

Um link que chega de fora só vai para o campo: o download começa quando você aperta Download.

A linha abaixo do campo define o download:

- **Save to**: a pasta. Clique para escolher outra; o app se lembra dela (`gui.download_dir`). Sem ela, começa na
  pasta do daemon (`daemon.download_dir`), se estiver definida, senão na pasta Downloads do sistema.
- **Turbo**: várias conexões ao mesmo tempo, com retomada (`kget -a`). Ligado por padrão.
- **Verify** (ligado por padrão): confere o SHA-256 do arquivo no fim. Sem um checksum esperado, só arquivos ISO são
  calculados. Ligado, mostra um campo **SHA256** para o checksum esperado, e uma diferença faz o download falhar e
  apaga o arquivo, inclusive em FTP e SFTP.
- **Start**: vazio começa agora; `03:00` começa na próxima vez que o relógio marcar 03:00; `2026-12-20 03:00` nesse
  dia (veja [Agendamento](#agendamento-e-banda)).
- **Tags**: separadas por vírgula, gravadas no histórico como o `--tag`.
- Para um torrent, **Choose Files…** (veja [Torrents](#torrents)).
- Para um link `http` ou `https` de um `.zip`, **Show Files…** lista o que há dentro, com o tamanho de cada arquivo e
  o total, sem baixar o arquivo inteiro. **Cancel** interrompe a leitura. A prévia foi contribuição de
  [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).

### Links com padrão

Um link como `https://example.com/f[01-10].zip` ou `https://example.com/{us,eu}/f.zip` vale por vários arquivos (os
padrões do `kget --glob`: `[01-10]`, `[a-z]`, `[1-9:2]`, `{us,eu}`, até 10.000 arquivos). O formulário diz quantos são
e os lista antes de começar, e **Download** adiciona todos, cada um com o seu arquivo. **Start** e **Tags** valem para
todos; **SHA256** é para um arquivo só. Um padrão que não pode ser usado diz o motivo. Marque **Download the link
exactly as written** quando os colchetes ou as chaves fazem parte do nome.

Sem o daemon, o app roda 8 downloads por vez e os outros esperam como Queued. Com ele, vale o limite do daemon
(`daemon.max_concurrent`), e os arquivos têm de ir para dentro da pasta dele.

Os padrões foram contribuição de [yehia2amer](https://github.com/yehia2amer)
([#14](https://github.com/davimf721/KGet/pull/14)).

## Os cards de download

![Cards de download: baixando com o gráfico de velocidade, concluído com o SHA256, com falha e o erro, e pausado](../docs/images/desktop-cards.png)

Cada download é um card com o nome, o tipo (TORRENT, ISO, TURBO), o estado e o link. Um download em andamento
mostra a barra de progresso, a porcentagem, um pequeno gráfico de velocidade, a velocidade e o tempo restante. Os
botões dependem do estado:

| Estado | Botões |
|--------|--------|
| Downloading, Verifying | Cancel |
| Queued | Remove |
| Completed | Open, Show in Folder, Remove; Copy SHA256 quando foi verificado |
| Failed, Cancelled | Retry, Remove (Log In no lugar de Retry quando o servidor recusou o login) |
| Paused | Resume, Remove |

Todo card tem **Copy URL**. Um card com falha mostra o erro, com **Copy Error** para copiar o texto inteiro.
Quando o [comando de uma regra](#regras-e-tags) rodou depois do download, o card diz isso ("Rule 'Notify' ran
notify-send") ou, em cor de aviso, por que ele falhou; passar o mouse sobre a linha mostra o fim do que ele imprimiu.

Cancel, Pause All e Quit mantêm o que foi baixado: Retry e Resume continuam a partir do arquivo parcial (`.part`, e o
estado `.kget` de um download turbo) em vez de começar de novo.

## Agendamento e banda

O **Start** da linha de adicionar adia um download: o card diz "Starts 03:00" (Queued) e o download espera na fila
até lá. Um download agendado que volta [depois de reiniciar](#downloads-inacabados-depois-de-reiniciar) aparece como
Paused: o Resume mantém o horário se ele ainda não chegou.

<img src="../docs/images/desktop-bandwidth.png" alt="A parte de baixo da barra lateral: limite de 2.0 MB/s do perfil Daytime, quando ele muda e a opção Metered network" width="180">

O pé da barra lateral mostra o limite de velocidade em vigor: "No speed limit", "Limit 2.0 MB/s" com o perfil por
horário em vigor, e quando ele muda da próxima vez. No modo de rede limitada, mostra "Metered network: 256 KB/s" ou
"Metered network: downloads paused". Os perfis e as configurações de rede limitada ficam na seção `bandwidth` do
`config.json`, as mesmas que o daemon e o `kget queue throttle` usam (veja
[Daemon e fila](README.pt-BR.md#daemon-e-fila) no README).

**Metered network** liga e desliga o modo de rede limitada: os downloads caem para o limite desse modo, ou pausam,
como diz o `bandwidth.metered`. O limite de velocidade por download fica em [Settings](#settings).

## Bandeja e notificações

No Windows, e nos desktops Linux com bandeja, o KGet põe um ícone na bandeja do sistema. O menu mostra quantos
downloads estão ativos e tem **Open KGet**, **Pause All** e **Quit KGet**; um clique com o botão esquerdo abre a
janela.

![O menu da bandeja no Xfce: 2 downloads ativos, Open KGet, Pause All e Quit KGet](../docs/images/desktop-tray.png)

Fechar a janela então mantém o KGet rodando na bandeja, e os downloads continuam (uma notificação avisa na primeira
vez). **Quit KGet** encerra o app. Quando os downloads rodam no app e algum está em andamento ou na fila, o app
pergunta antes, porque sair os interrompe; o que foi baixado fica guardado, e eles voltam à lista na próxima vez que
você abrir o KGet. Com o daemon ele não pergunta: os downloads continuam lá.

Sem bandeja (veja [Limites conhecidos](#limites-conhecidos)), fechar a janela encerra o app, com a mesma pergunta.

O app mostra uma notificação do sistema quando um download termina ou falha.

## Histórico

![O histórico com o campo de busca e os filtros extras abertos](../docs/images/desktop-history.png)

**History**, na barra lateral, lista os downloads registrados, do mais novo ao mais antigo, com os filtros do
`kget --history`. Os horários são os do relógio do computador. Mostra no máximo 500 de cada vez e avisa "(first 500
shown)" quando há mais.

- um campo de busca (URL ou nome do arquivo) e o estado (Completed, Failed, Cancelled, Handed off);
- a ordem: mais novos, mais antigos, maiores, menores, nome, mais rápidos;
- **More Filters**: tipo (`video`, `iso,zip`...), domínio, protocolo, tags e desde/até (`7d`, uma data...).

Cada item tem **Download Again** (começa de novo na pasta atual), **Copy URL**, **Show in Folder** e **Open** quando
o arquivo está lá, e **Remove**, que o tira do histórico e deixa o arquivo. **Reload** lê o histórico de novo; os
downloads da linha de comando também aparecem.

Um item marcado com **link saved without its secret** tinha um token, chave ou senha no link, que o KGet não guarda,
por segurança. O **Download Again** então pede o link: copie-o do site outra vez e clique em **Paste Link**. O **Copy
URL** o copia com `***`, e essa cópia não baixa. Depois de uma atualização que limpou links antigos, o app diz uma vez
quantos foram. A opção fica em [Settings](#settings), **Privacy**.

## Torrents

Os torrents baixam no próprio app (o cliente BitTorrent embutido). Para um link magnet ou um arquivo `.torrent`,
**Choose Files…** lê a lista de arquivos (do swarm, no caso de um magnet) e deixa marcar os arquivos a baixar, como
o `--select`; **All** e **None** marcam tudo ou nada.

Com o cliente embutido, um arquivo que você não escolheu ainda pode aparecer na pasta do download, às vezes com o
tamanho cheio: as peças de um torrent atravessam a fronteira entre arquivos, então a peça que ele divide com um arquivo
escolhido também é gravada nele. Só essa peça ocupa espaço em sistemas de arquivos com arquivos esparsos (APFS, ext4,
Btrfs, NTFS). Em exFAT, FAT32 (muitos pendrives e cartões de memória) ou HFS+ (discos externos antigos de Mac) o
arquivo ocupa o tamanho cheio, então escolha uma pasta em outro sistema de arquivos ou reserve esse espaço. Os arquivos
não escolhidos podem ser apagados quando o download e o compartilhamento terminarem: a peça dividida é necessária para
semear ou conferir o torrent de novo.

![A janela Choose Files com alguns arquivos do torrent marcados](../docs/images/desktop-torrent-files.png)

O card de um torrent em andamento mostra os peers, a velocidade de envio e a proporção. **Swarm** abre os detalhes
(**Hide Swarm** os fecha): peers, seeders e leechers, velocidades, baixado e enviado, proporção, tempo semeando,
arquivos e tracker.

Quando um torrent não recebe nada por 15 segundos, o card diz o motivo e há quanto tempo: ninguém enviou ainda a lista
de arquivos do link magnet, nenhum peer foi encontrado, nenhum peer responde (a rede pode bloquear BitTorrent, ou os
peers estão offline), ou há um peer conectado que não envia nada. O KGet conecta de novo sozinho; não é preciso
apertar nada.

## Regras e tags

**Rules & Tags** mostra e muda as regras inteligentes, como o `kget --rules`. Elas separam os downloads em pastas e
põem tags por domínio, extensão, categoria, protocolo, tipo MIME, padrão de URL ou tamanho.

![A lista de regras e o formulário New rule](../docs/images/desktop-rules.png)

- **Organize downloads** liga ou desliga as regras; **Built-in rules** liga as regras que vêm com o KGet, listadas
  abaixo das suas e aplicadas depois delas.
- **Add Rule** abre o formulário: **When** (domínios, extensões, categorias, protocolos, tipos MIME, glob ou regex de
  URL, tamanho mínimo e máximo) e **Then** (pasta, como `ISOs/{domain}/{date:%Y-%m}`, tags, conexões, limite de
  velocidade, extrair, recusar sem checksum, um comando a rodar).
- Cada regra pode ser desligada, editada, movida para cima ou para baixo (vale a primeira que bater) ou apagada.
- **Test a URL** mostra qual regra um link atende e para onde o arquivo iria, como o `kget --rules test`. Ele não
  consulta o servidor, então regras por tipo MIME ou tamanho nunca batem no teste.

As mudanças vão para o `config.json` na hora. Se as regras mudaram fora do app desde que a aba as leu, a mudança é
recusada e a aba as recarrega. As tags digitadas na linha de adicionar são gravadas junto com as da regra que bater.

**Run** roda um programa quando o download que bate com a regra é salvo, como o `run` do `kget --rules add`. Digite o
programa e os argumentos numa linha, separados como a linha de comando os separa (aspas agrupam palavras); o formulário
mostra a lista que entendeu, `program: notify-send [Downloaded] [{path}]`. No Windows, ponha entre aspas simples um
caminho com contrabarras (`'C:\Tools\scan.exe' {path}`): fora das aspas a contrabarra some, e o formulário avisa quando
isso acontece; entre aspas duplas ela ainda escapa o caractere seguinte, então `\\servidor\pasta` perderia uma. Nos
argumentos, `{path}` é o arquivo salvo, `{name}` o nome dele, `{url}` o link (sem usuário nem senha) e `{size}` o
tamanho em bytes. O programa roda sem shell (`$VAR`, `|` e `;` não significam nada), na pasta do arquivo, sem entrada, e
é parado depois de **Run time limit** segundos (600 quando vazio, no máximo 3600). Ele não roda quando o arquivo foi
pulado (uma duplicata, ou um arquivo mantido como estava). Um programa que falha vira um aviso no card do download,
nunca um download com falha. O formulário recusa o que o `kget --rules add` recusa: um marcador desconhecido, um
marcador no lugar do programa, um tempo limite sem comando.

## Settings

![A aba Settings](../docs/images/desktop-settings.png)

**Settings** reúne configurações que a linha de comando salva com `kget --save-config`, e duas do próprio app:

- **Proxy**: ligado ou desligado, tipo (HTTP, HTTPS, SOCKS5), host, porta, usuário e senha. A senha vai para o
  keychain do sistema, nunca para o `config.json`.
- **Speed**: o limite de velocidade de cada download (`500K`, `2MB`, `1.5G`; vazio para nenhum) e as conexões de um
  download turbo (de 1 a 32).
- **Torrent**: a porta de escuta. Vazia é automática: a primeira livre de 6881 a 6889 e, depois, qualquer uma livre.
  Uma porta definida aqui é a única usada, então os torrents rodam um por vez.
- **Downloads folder**, com **Browse…**: a pasta do **Save to** do app (`gui.download_dir`, que o `--save-config`
  não grava).
- **Privacy**: **Send Referer automatically** (`optimization.auto_referer`, ligado por padrão). Diz ao site que o
  download vem do próprio endereço dele; alguns sites recusam downloads sem isso.
  **Hide secrets in links** (`privacy.hide_link_secrets`, ligado por padrão) mostra e grava `***` no lugar de um
  token, chave ou senha do link. O custo: um arquivo assim não pode ser baixado de novo pelo histórico. Ligar a opção
  pede confirmação, porque também limpa os links já guardados, na hora e sem volta. Desligar mantém inteiros os links
  novos e não traz os antigos de volta.
- **Updates**: **Look for a new version of KGet once a day** (`gui.check_updates`, ligado por padrão), para o aviso
  na [barra de status](#a-janela-principal).

**Save** grava no `config.json`; **Revert** descarta as mudanças. Se alguma dessas configurações mudou fora do app
desde que a aba a leu, salvar é recusado e a aba recarrega. Os downloads iniciados depois de salvar usam as novas
configurações; com o daemon, veja [Usar o app com o daemon](#usar-o-app-com-o-daemon).

## Login em servidores FTP, SFTP, WebDAV e HTTP

Quando um servidor recusa o login (ou pede um), o download falha e abre a janela **Log In**: digite usuário e senha
e aperte **Log In**, e o download começa de novo com eles. O botão **Log In** do card abre a janela de novo.

![A janela Log In com um usuário preenchido e a opção do keychain](../docs/images/desktop-login.png)

- **Save the password in the system keychain** guarda a senha (no Gerenciador de Credenciais do Windows, ou no
  Secret Service no Linux) depois que o servidor a aceita. Usa a mesma entrada do `kget --credentials add`, como
  `ftp://alice@files.example.com`.
- Quando o keychain já tem uma senha para aquele servidor, a janela preenche o usuário; deixe a senha vazia para usar
  a salva.
- Um link FTP, SFTP ou WebDAV com o usuário (`ftp://alice@host/arquivo`) acha sozinho a senha salva, como na linha de
  comando. O HTTP não lê o keychain sozinho: a janela abre quando o servidor responde 401, com a senha salva
  oferecida.
- O SFTP também tenta o agente SSH e as suas chaves antes de pedir senha. Na primeira conexão com um servidor, a
  chave dele entra no `~/.ssh/known_hosts`; uma chave que mudar depois é recusada.

Uma senha digitada sem salvar fica na memória, para aquele download (com o daemon, no arquivo de fila privado do
daemon até o job ser removido). Ela nunca vai para a lista de
[downloads inacabados](#downloads-inacabados-depois-de-reiniciar) do app, então depois de reiniciar você faz login
de novo (ou salva a senha da primeira vez).

## Downloads inacabados depois de reiniciar

Quando os downloads rodam no app, os inacabados (na fila, em andamento, pausados, com falha ou cancelados) voltam
quando você abre o KGet de novo: aparecem como Paused (os Failed e Cancelled mantêm o estado), e **Resume** ou
**Retry** continua cada um a partir do arquivo parcial.

A lista fica em `gui-downloads.json` na pasta de configuração (`%APPDATA%\kget` no Windows, `~/.config/kget` no
Linux). Ela não guarda senhas. Os downloads do daemon não ficam nela; o daemon tem a própria fila.

## Usar o app com o daemon

Se o `kget daemon` estiver rodando quando o app abre, os downloads vão para a fila do daemon: a barra lateral diz
"Downloads run in the daemon", e os downloads continuam com a janela e o app fechados. Os jobs do daemon na
fila, em andamento e terminados aparecem como cards, inclusive os adicionados por outros clientes, como o
`kget queue add`.

- O app nunca inicia o daemon. Inicie com `kget daemon` antes de abrir o app (veja
  [Daemon e fila](README.pt-BR.md#daemon-e-fila) no README).
- O daemon só salva dentro da pasta dele (`daemon.download_dir`, a pasta Downloads do sistema por padrão), e o app
  avisa quando o **Save to** está fora dela. Um daemon iniciado com `--allow-outside-download-dir` salva em qualquer
  lugar.
- Salvar em Settings ou em Rules & Tags faz o daemon reler o `config.json` (como o `kget daemon reload`): os
  downloads que ele iniciar depois usam as novas regras, tags, banda e configurações. Só a seção `daemon` dele
  (pasta, concorrência) espera uma reinicialização. Se o daemon não conseguir reler o arquivo, o app avisa.
- Se o daemon parar, o app avisa e passa a rodar os novos downloads ele mesmo. Retry ou Resume num card do daemon
  pergunta ao daemon de novo: quando ele responde, o app volta a usá-lo (um download nunca é iniciado duas vezes).

Sem o daemon, os downloads rodam no app ("Downloads run in this app") e param quando você o fecha.

## Quando a fila terminar

![A janela When the queue finishes com Shut down escolhido e a contagem regressiva com Cancel](../docs/images/desktop-when-done.png)

Com o daemon, o pé da barra lateral diz o que o daemon faz quando não sobrar download na fila, agendado, em
andamento ou pausado: "When done: nothing", "When done: shut down (once)". **Change** abre a janela **When the queue
finishes**, a mesma configuração do `kget queue when-done`:

- **Nothing**, **Shut down the computer**, **Put the computer to sleep** ou **Run a command**. Um comando é o
  programa e os argumentos numa linha, separados como a linha de comando os separa; ele roda sem shell (`$VAR`, `|`
  e `;` não significam nada) e é parado depois de 10 minutos.
- **Every time the queue finishes** mantém a escolha; senão ela acontece uma vez e volta para Nothing.

O daemon guarda a escolha, então ela acontece mesmo com o app fechado, e depois de o daemon reiniciar. Sem o daemon
essa linha não aparece: os downloads que rodam no app param quando ele fecha.

Desligar e suspender esperam 60 segundos antes (por padrão). Enquanto isso, uma barra por cima de todas as abas diz
"Shutting down in 42 s" (ou "Going to sleep") com **Cancel**, e o app pede ao sistema para chamar a atenção para a
janela. O `kget queue when-done cancel` também interrompe, assim como salvar uma nova escolha. Quando a ação falhou da
última vez (o sistema recusou, o comando falhou), passar o mouse sobre a linha da barra lateral mostra o motivo; o
daemon também o grava no `daemon.log`.

## Links kget://

O instalador do Windows e o `.deb` registram o esquema `kget://`, então links como
`kget://download?url=<link com percent-encoding>` (e a forma antiga `kget://host/caminho`, lida como
`https://host/caminho`) abrem o KGet com o link no campo de URL. O download só começa quando você aperta Download.

## Limites conhecidos

- **Nomes em outras escritas**: nomes de arquivo em chinês, japonês, coreano, árabe, hebraico, tailandês e hindi são
  desenhados com uma fonte do sistema. No Linux, instale uma se aparecerem como quadrados (como `fonts-noto-cjk`). As
  letras árabes e hebraicas aparecem da esquerda para a direita e sem ligação; as do hindi também ficam sem ligação.
- **Bandeja no Linux**: o ícone precisa de um desktop com bandeja do sistema (KDE, Xfce, Cinnamon, MATE, o GNOME do
  Ubuntu). O GNOME padrão precisa da extensão AppIndicator. Sem bandeja, fechar a janela encerra o KGet.
- **Arrastar links do navegador**: a janela só recebe arquivos. Arrastar um link de uma página não faz nada, e no
  Wayland nada que é solto chega ao app. Copie o link (com **Suggest copied links** ligado, o app o oferece) ou cole
  com Ctrl+V.
- O AppImage e os executáveis simples não registram os links `kget://`; o `.deb` e o instalador do Windows registram.
