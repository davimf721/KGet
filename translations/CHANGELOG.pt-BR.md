# Changelog

[English](../CHANGELOG.md) | [Português](CHANGELOG.pt-BR.md) | [Español](CHANGELOG.es.md)

Todas as mudanças notáveis neste projeto serão documentadas neste arquivo.

O formato é baseado em [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
e este projeto adere ao [Versionamento Semântico](https://semver.org/spec/v2.0.0.html).

## [1.11.0] - 2027-01-01

**Windows, instalado pelo `.msi`: feche o KGet antes de atualizar da 1.10.0.** O instalador fecha o que estiver aberto
sem perguntar. A partir da 1.11.0, o KGet se recusa a atualizar com outro aberto e lista o que fechar.
Também nesta versão: um download retomado não termina mais como completo com parte do arquivo faltando, um torrent que
não recebe dados termina com erro em vez de esperar para sempre, cada gravação de uma transmissão ao vivo fica em um
arquivo próprio, foram corrigidos mais casos em que o KGet podia mexer no arquivo de outro programa, e o
`kget --remux` copia um arquivo de mídia para outro formato sem recodificar.

### Adicionado
- **Política de privacidade:** o [PRIVACY.md](https://github.com/davimf721/KGet/blob/main/PRIVACY.md) (em inglês) diz o
  que o KGet guarda no seu computador, o que envia e para quem, e como apagar. O pacote do winget aponta para ele.
- **Remux:** `kget --remux <formato> <arquivo>` copia um arquivo de mídia local para outro
  contêiner com ffmpeg, sem recodificar, mantendo todas as faixas de vídeo, áudio e legenda.
  Faixas de dados, como o timecode de um `.mov` de câmera ou celular, ficam de fora. Nunca
  grava sobre a própria entrada, uma execução com falha ou cancelada (Ctrl+C) deixa os
  arquivos existentes como estavam e nenhum arquivo parcial para trás, e um nome em `-O` de
  formato diferente do pedido é recusado. Para quem usa a biblioteca: `kget::remux_lossless` faz
  o mesmo, e `remux_lossless_until` pode ser cancelada.
  Contribuição de [yehia2amer](https://github.com/yehia2amer)
  ([#17](https://github.com/davimf721/KGet/pull/17)).
- **O tempo que um torrent espera sem dados, em mais lugares:** `kget queue add --torrent-stall-timeout <duração>`
  define esse tempo para um job do serviço, e `--via-daemon` agora repassa a opção (antes era recusada). O `submit`
  do serviço aceita `torrent_stall_timeout_secs`, e a ferramenta `download` do servidor MCP também. Para escolher uma
  vez para todo torrent, defina `"stall_timeout_secs"` (segundos) na seção `torrent` do `config.json`. O tempo do
  próprio job vem primeiro, depois `KGET_TORRENT_STALL_TIMEOUT`, depois a configuração. `0` continua esperando para
  sempre, e sem nenhum deles o tempo é de 10 minutos para um torrent que não tem nada e 60 para um que já tem dados.

### Alterado
- **Atualizar a instalação pelo `.msi` do Windows pede para fechar o KGet antes:** o `kget update` e o botão **Update**
  do app não abrem mais o instalador enquanto outro `kget` ou `kget-gui` da mesma instalação estiver aberto. O
  instalador o fechava sem perguntar e parava os outros programas do terminal dele, como um Ctrl+C. Agora o KGet lista
  o que fechar, com os números dos processos (PID), e termina com erro (`update_in_use` com `--jsonl`). O daemon conta:
  pare-o com `kget daemon stop` (o app para o próprio daemon sozinho). A extensão do navegador não conta: ela inicia o
  KGet de novo. O `winget upgrade` e um `.msi` que você mesmo abre não passam pelo KGet e continuam fechando o que
  estiver aberto.
- **Verificação ao retomar:** continuar um `.part` com `-c` baixa de novo os últimos 4 KB e
  compara com o arquivo em disco; se o conteúdo no servidor mudou, o download recomeça. Uma
  resposta `206` sem `Content-Range`, ou com um inesperado, nunca é anexada. Contribuição de
  [yehia2amer](https://github.com/yehia2amer) ([#15](https://github.com/davimf721/KGet/pull/15)).
- **Um torrent sem dados não espera mais para sempre:** um torrent que não recebeu nada por 10 minutos, ou que parou
  no meio por 60 minutos, agora termina com o erro `torrent_stalled`, que diz isso e permite tentar de novo. O que foi
  baixado fica, e tentar de novo continua dali. `--torrent-stall-timeout <duração>` muda o tempo (`0` espera para
  sempre, como antes); `KGET_TORRENT_STALL_TIMEOUT=<duração>` faz isso para todo download, também no serviço e nos
  apps. Nos dois, número sem unidade vale minutos.
- `kget queue list` mostra, embaixo de um torrent em andamento, por que ele não recebe nada e há quanto tempo, como
  os apps já fazem.

### Corrigido
- **Um checksum errado não apaga mais o arquivo de outro programa:** com `--checksum`, `--checksum-url`, e `--sha256` em
  FTP e SFTP, o arquivo já tinha o nome final enquanto era conferido. Se outro programa pusesse um arquivo próprio ali
  nesse meio-tempo e o checksum estivesse errado, o KGet apagava esse arquivo. Agora o download é conferido enquanto
  ainda é um arquivo `.part` e só ganha o nome se o checksum estiver certo. Um arquivo que ele substituiria fica
  intacto até lá.
- **Um arquivo criado no último instante não se perde mais:** quando outro programa criava um arquivo com o nome de um
  download no momento em que o download terminava, o KGet gravava por cima. Agora esse arquivo fica e o download ganha
  um nome livre, como `nome (1)`. Vale para HTTP, turbo, FTP, SFTP e WebDAV. Em discos que não renomeiam num passo só
  (exFAT e FAT32 no macOS), resta um caso: um programa que grave por cima do nome final no último instante perde o
  arquivo dele.
- **Um serviço morto não toma mais arquivos de outros programas como seus:** se o `kget daemon` fosse encerrado à força
  enquanto um download conectava, e outro programa pusesse um arquivo com aquele nome na pasta, o download retomado
  gravava por cima, ou continuava um `.part` que não era dele. Agora o serviço anota no disco qual arquivo é do download
  antes de ele ganhar o nome. Um arquivo de outro programa com o nome final fica, e o download ganha um nome livre. Um
  `.part` que não é do download não é mais continuado: o download recomeça, por cima dele, como faz um download novo.
  Um limite: em disco FAT ou exFAT no Linux, um `.part` não é reconhecido como do download depois que o disco é
  montado de novo (uma queda de energia, por exemplo), e esse download recomeça do zero.
  Enquanto um download terminado toma o lugar de um arquivo, esse arquivo é por um instante um `.kget-<id>.swap` oculto
  ao lado dele. Se o KGet for encerrado à força nesse momento, o oculto pode ficar; o próximo download para aquele nome
  o apaga, ou devolve a ele um nome visível.
- **Pausar e Retomar uma transmissão ao vivo (yt-dlp):** cada gravação de uma transmissão ao vivo agora tem um
  arquivo próprio, com o segundo do início no nome (`Título 2026-12-31 17_21_05.mp4`). Antes, Retomar no mesmo
  minuto encontrava a primeira gravação e dava o job como concluído, sem gravar mais nada. O que fica na pasta ao
  pausar ou cancelar uma transmissão: se o yt-dlp e o ffmpeg fecham o arquivo em até cinco segundos, um `.mp4` que
  toca, com o nome final; se não, um `.part`. Retomar grava a partir daquele momento em outro arquivo: o que foi
  transmitido no intervalo não é gravado, e os arquivos anteriores não são tocados. O histórico lista a gravação
  pausada com o arquivo dela.
- **A lista com uma transmissão ao vivo pausada (app do macOS e `kget-gui`):** uma gravação pausada ou cancelada
  mostra o nome e o tamanho do arquivo dela, e Retomar os limpa, porque a próxima gravação é outro arquivo. No app do
  macOS, "Remove and Delete File" enquanto grava de novo não apaga nenhum arquivo: as gravações anteriores e a que
  está em curso ficam na pasta. Uma gravação parada também não é apagada, e o app avisa. Para quem usa a biblioteca
  (`kget::app`): a nova mensagem `WorkerToGuiMessage::Saved` leva o caminho e o tamanho.
- **O fim de um download no app do macOS, sem a fila:** a última linha do motor podia se perder quando ele terminava,
  e a linha do download ficava sem o nome do arquivo salvo ou sem a mensagem de erro.
- **Abrir uma transmissão ao vivo parada (app do macOS e `kget-gui`):** uma gravação pausada ou cancelada, com o
  arquivo no lugar, tem "Open" e "Show in Finder" ("Show in Folder" no `kget-gui`). Os outros downloads parados não:
  o arquivo deles está incompleto. No app do macOS, "Remove and Delete File" durante a gravação, sem a fila, agora
  também avisa que a gravação ficou, e o aviso de fila indisponível não esconde mais essa mensagem. Para quem usa a
  biblioteca (`kget::app`): `WorkerToGuiMessage::Saved` também leva `kept_existing`.
- **Retomar no app do macOS, sem a fila:** Retomar no instante em que o download pausado terminava podia mostrá-lo como
  cancelado, sem começar de novo. As versões 1.9.0 a 1.10.0 têm esse defeito.
- **O link de um download concluído podia ficar no arquivo da fila até o serviço iniciar de novo:** a fila remove os
  segredos de um link quando o download termina, mas uma cópia antiga daquela linha podia ficar em espaço não usado do
  `jobs.db`. Só o início seguinte do serviço a removia. Agora o arquivo é reescrito quando a fila não tem mais o que
  fazer e quando o serviço para. O arquivo sempre foi legível só pelo dono.
- **Um download retomado podia terminar como completo faltando parte do arquivo:** com um servidor que não informa o
  tamanho do arquivo ao responder uma retomada, e que envia menos do que foi pedido, o `kget -c` tomava o fim dessa
  resposta pelo fim do arquivo. Agora ele pede o resto, pedaço por pedaço, até o servidor dizer que não há mais. Um
  servidor que envia em pedaços um arquivo de tamanho conhecido também não esgota mais as tentativas. Se um servidor
  assim recusa esse último pedido (um link que só funciona uma vez, por exemplo), o download termina com o erro dele
  e o `.part` fica guardado: um erro não é tomado pelo fim do arquivo.
- **App de desktop, Rules & Tags:** a pasta de uma regra não tem mais um quadrado vazio antes dela; a linha agora diz
  `folder=ISOs tags=linux`.
- **Uma atualização cancelada do app não pede mais a versão nova:** se você cancelasse enquanto o app de desktop ainda
  baixava a lista de checksums, o KGet pedia a versão nova e só então parava. Agora ele para antes desse pedido. Nada
  era instalado em nenhum dos casos.
- **Cancelar um vídeo encerra também o ffmpeg dele:** quando o yt-dlp baixava pelo ffmpeg (uma transmissão ao vivo,
  por exemplo), cancelar ou pausar encerrava só o yt-dlp. O ffmpeg seguia baixando, o item aparecia como cancelado, e o
  `kget`, o Retomar e a saída do app esperavam o ffmpeg terminar sozinho. Agora o yt-dlp e tudo o que ele iniciou são
  encerrados juntos, também quando o serviço para ou o app é fechado. No macOS e no Linux eles recebem primeiro o
  pedido para parar, para o ffmpeg fechar o arquivo, e são encerrados de vez depois de cinco segundos.
- **yt-dlp no Windows:** o KGet também procura o yt-dlp e o ffmpeg nas pastas do winget, Scoop, Chocolatey, pipx e
  `pip --user`, e não mais em pastas do macOS. Quando falta o yt-dlp, a mensagem diz como instalá-lo no seu sistema,
  em vez de sempre sugerir o `brew`.
  Contribuição de [yehia2amer](https://github.com/yehia2amer) ([#167](https://github.com/davimf721/KGet/pull/167)).

### Segurança
- **Linux, conexão mais segura com o desktop:** outro programa do mesmo usuário podia cortar a ligação do KGet com o
  D-Bus, o canal que ele usa para as senhas salvas, as notificações, o ícone da bandeja e os leitores de tela, ou fazer
  o app de desktop usar muita memória (RUSTSEC-2026-0740, RUSTSEC-2026-0741). O KGet agora usa versões corrigidas das
  bibliotecas `zbus` e `zvariant`. Elas também trazem a correção do RUSTSEC-2026-0724 que faltava para o ícone da
  bandeja e o suporte a leitores de tela. A falha não dava acesso a arquivos nem a senhas, e o macOS e o Windows não
  eram afetados.
- **Linux, `zbus` mais novo:** a biblioteca que o KGet usa para falar com o desktop tinha uma falha que podia fazer um
  programa parar de responder a ele (RUSTSEC-2026-0752). No KGet, isso só podia afetar o ícone da bandeja e o suporte a
  leitores de tela do app de desktop, e não conhecemos nenhum caso. Agora são usadas versões corrigidas; o macOS e o
  Windows não eram afetados.

### Desenvolvimento
- **Guia do app de desktop:** `docs/DESKTOP.md` e suas traduções agora mostram as telas que descrevem, tiradas da
  1.10.0.
- **Os testes nunca mexem no seu próprio KGet:** alguns testes das versões até a 1.10.0 abriam o histórico real do
  computador em que rodavam, e podiam tirar segredos dos links salvos ali. Agora cada teste tem uma configuração
  temporária, e o KGet para com uma mensagem se `KGET_TEST` estiver definida e `KGET_CONFIG_DIR` não. Isso inclui o
  `cargo run` neste repositório: defina `KGET_CONFIG_DIR` com uma pasta de testes. O `run-tests.sh` cria uma.
- **Testes do app de macOS:** os processos auxiliares dos testes terminam sozinhos quando uma rodada é interrompida, e
  cada classe de testes usa uma pasta de configuração própria.
- **Sem dependências retiradas:** sete pacotes estavam em versões que os autores retiraram do crates.io (`serde`,
  `serde_core`, `serde_derive`, `async-executor`, `clipboard-win`, `owned_ttf_parser` e `pin-project-lite`). Agora estão
  em versões corrigidas. O defeito do `async-executor`, usado pelo app de desktop no Linux, podia em casos raros usar
  memória já liberada quando uma conexão D-Bus fechava.

### Notas de atualização
- **Windows, instalado pelo `.msi` ou pelo winget: feche tudo antes desta atualização.** Quem faz a atualização a partir
  da 1.10.0 ainda é a 1.10.0, que não confere o que está aberto. Espere os downloads ou pause-os, saia do app de
  desktop, feche qualquer `kget` em um terminal e rode `kget daemon stop`. Senão o instalador os fecha, e outros
  programas no mesmo terminal de um `kget` também podem parar, como com Ctrl+C. Se você atualiza pela janela do próprio
  app, deixe só ela aberta.
- **Torrents que não recebem dados agora terminam com erro:** depois de 10 minutos sem nada, ou de 60 minutos parados no
  meio. O que foi baixado fica, e tentar de novo continua dali. Para esperar para sempre, como antes,
  ponha `"stall_timeout_secs": 0` na seção `torrent` do `config.json`, ou use `--torrent-stall-timeout 0` em um só
  download.
- **Confira arquivos que você retomou com `kget -c`:** com um servidor que não diz o tamanho do arquivo ao responder a
  uma retomada, e que envia menos do que foi pedido, versões anteriores podiam salvar como completo um arquivo
  incompleto. É raro, e esta versão não conserta esses arquivos. Se um deles não abrir, ou o checksum estiver errado,
  baixe de novo.
- **O daemon:** se ele estava em execução durante a atualização, reinicie-o (`kget daemon stop` e depois `kget daemon`)
  para que use a versão nova.
- **Biblioteca (quebra):** três structs têm um campo público novo: `DownloadJob` e `SubmitParams` têm
  `torrent_stall_timeout_secs`, e `TorrentConfig` tem `stall_timeout_secs`. Código que monta uma delas escrevendo
  todos os campos deixa de compilar: acrescente o campo, ou termine com `..Default::default()`. Código que parte
  de `DownloadJob::new(url)`, de `SubmitParams::new(url)` ou de `TorrentConfig::default()` e altera campos não
  precisa mudar. Configurações salvas e clientes JSON do serviço não são afetados: os três campos são opcionais.

## [1.10.0] - 2026-12-27

**Leia antes de atualizar.** Na primeira vez que o KGet 1.10.0 abre o histórico, ele remove segredos como `?token=...`
dos links que já estão guardados lá. **Isso não pode ser desfeito.** Para manter esses links, feche o KGet e coloque a
linha `"privacy": {"hide_link_secrets": false}` no `config.json` antes de atualizar; onde fica esse arquivo, e os outros
passos, estão nas Notas de atualização abaixo. O KGet 1.9 não tem um comando para isso.
**A 1.10.0 também corrige uma perda de arquivos que afeta as versões 1.8.0 a 1.9.3:** um download da fila em segundo
plano podia substituir outro arquivo de mesmo nome, ou se misturar com ele. As Notas de atualização dizem quais
arquivos conferir.
Também há novidades: os apps de macOS, Windows e Linux se atualizam pela própria janela, os downloads do app de macOS
continuam com a janela fechada, links com padrão e o conteúdo de um ZIP aparecem antes do download, e os torrents não
ficam mais parados em 0% sem explicação.

### Adicionado
- **Listar as URLs de um padrão:** `kget --expand-url "https://example.com/f[01-10].zip"` mostra
  as URLs que o `--glob` baixaria, sem baixar. Com `--jsonl` é um evento `url_list` com o
  caminho de cada arquivo, para apps que usam a CLI. Na biblioteca, `expand_url_jobs` devolve
  os downloads e `UrlPatternError` diz o que está errado. Usa os padrões do `--glob`,
  contribuição de [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **App do macOS, um só conjunto de ajustes:** a pasta de downloads, o limite de velocidade e o caminho
  do yt-dlp escolhidos em Settings agora também são gravados no `config.json`, então a fila de downloads
  e a extensão do navegador usam os mesmos. O limite de velocidade é dividido entre todos os downloads
  da fila. Se a fila ainda não pode salvar na pasta escolhida, a tela avisa e oferece reiniciá-la; os
  downloads dela pausam e continuam.
- **Padrões de URL na fila do daemon:** `kget queue add --glob "https://example.com/f[01-10].zip"`
  e `kget --glob --via-daemon` põem na fila um job por URL. O `-O` passa a ser a pasta, e nenhum
  arquivo é substituído. Usa os padrões do `--glob`, contribuição de
  [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14)).
- **Servidor MCP:** a nova ferramenta `preview_zip`, só de leitura, lista os arquivos de um ZIP, de uma
  URL ou de um arquivo dentro da pasta permitida, sem baixá-lo. `download` aceita `auto_referer`. A
  prévia de ZIP e o `Referer` automático são contribuição de [yehia2amer](https://github.com/yehia2amer)
  ([#16](https://github.com/davimf721/KGet/pull/16), [#13](https://github.com/davimf721/KGet/pull/13)).
- **App de desktop (Windows e Linux): ver o conteúdo de um ZIP antes de baixar.** Para um link `http` ou `https` de
  um `.zip`, **Show Files…** lista o nome e o tamanho de cada arquivo e o total. Usa a prévia de ZIP, contribuição
  de [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).
- **App do macOS, `Referer` automático:** Settings > Downloads > Privacy tem uma chave para desligá-lo, nos
  downloads do app e do daemon. `kget config set optimization.auto_referer false` faz o mesmo.
  O `Referer` automático foi contribuído por [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **App do macOS: ver o conteúdo de um ZIP antes de baixar.** Para um link `http` ou `https` de um
  `.zip`, a janela New Download tem **Show Files…**, com o nome e o tamanho de cada arquivo e o
  total. Usa a prévia de ZIP, contribuição de [yehia2amer](https://github.com/yehia2amer)
  ([#16](https://github.com/davimf721/KGet/pull/16)).
- **Interface de terminal:** um padrão de URL como `f[01-10].zip` ou `{a,b}.zip` mostra quantos
  links vai adicionar e pede confirmação. `z` lista os arquivos dentro do ZIP selecionado sem
  baixá-lo; Tab faz o mesmo com o link que está sendo digitado. As duas partem do trabalho de
  [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14),
  [#16](https://github.com/davimf721/KGet/pull/16)).
- **App do macOS, fila de downloads:** o app agora mostra a fila do daemon, com os downloads adicionados pelo
  `kget queue add` ou pela extensão do navegador, e permite pausar, retomar, cancelar e remover cada um. Eles
  continuam com a janela fechada, e o ícone da barra de menus mostra quantos estão em andamento. Se a fila parar ou
  não iniciar, o app diz o motivo e oferece iniciá-la.
- **App do macOS, Delete File Also** nunca apaga um arquivo que já existia antes do download, que nesse caso não
  baixou nada.
- **App de desktop (Windows e Linux), Referer automático:** Settings tem a chave **Send Referer automatically**,
  ligada por padrão. O `Referer` automático foi contribuído por [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **App do macOS, atualizações:** o KGet agora se atualiza pelo próprio app. Ele procura uma versão nova uma vez por
  dia, ou em KGet > Check for Updates..., e depois do clique em Update baixa a versão nova, confere o arquivo e pede
  para reiniciar. Os downloads ativos pausam e continuam na versão nova; se algo falhar, a versão atual permanece. A
  busca diária pode ser desligada em Settings > General.
- **App de desktop (Windows e Linux): atualizar o KGet pela própria janela.** O aviso de versão nova tem o botão
  **Update**: a versão nova é baixada e conferida enquanto você continua usando o KGet, e **Restart to Update** faz a
  troca e abre o app de novo. Quando a atualização vem de outro lugar, como o AUR, **How to Update** mostra o comando.
- **App do macOS, links com padrão:** um link como `https://example.com/f[01-10].zip` abre New Download, que mostra
  quantos arquivos ele gera e a lista; Download põe todos na fila. Uma chave baixa o link exatamente como está
  escrito. Os padrões foram contribuídos por [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **App de desktop (Windows e Linux), links com padrão:** um link como `https://example.com/f[01-10].zip` mostra
  quantos arquivos ele gera e a lista antes de começar; Download adiciona todos. Uma caixa baixa o link exatamente
  como está escrito. Os padrões foram contribuídos por [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **`kget config set CHAVE VALOR`** grava `daemon.download_dir`, `ytdlp_path` ou `bandwidth.limit` no
  `config.json`, mantém o resto do arquivo e avisa o daemon em execução. Com `--json`, imprime uma
  linha que diz se o daemon já segue o ajuste ou precisa reiniciar.
- **Limite de velocidade para a fila toda:** `bandwidth.limit` vale quando nenhum perfil de horário
  está em vigor e o modo de rede limitada está desligado. Os downloads em andamento seguem na hora.
- **Repetir um download concluído:** programas que usam o daemon podem pedir (`repeat`) que ele baixe de novo um
  job concluído com as mesmas opções e os mesmos cabeçalhos. O primeiro arquivo é mantido e o novo vira
  `nome (1)`; com `replace: true`, o arquivo novo toma o lugar dele quando estiver completo.
- **Baixar de novo no app do macOS:** clique com o botão direito num download concluído da fila. Para um arquivo
  comum a opção é **Download Again and Replace File**, e o arquivo novo só toma o lugar do primeiro quando estiver
  completo. Para um vídeo, um torrent ou um modelo de IA ela é **Download Again**; um vídeo que ainda está na pasta
  não é baixado duas vezes. Se a opção não aparecer depois de uma atualização, reinicie a fila quando o app oferecer.
- **App do macOS, sair com downloads em andamento:** o app agora pergunta o que fazer: continuar em segundo
  plano, pausar ou não sair. Sem nada baixando, ele sai direto. Enquanto ainda há links indo para a fila,
  ele mostra quantos faltam e quantos se perdem ao sair agora. Os downloads que rodam no próprio app param e
  continuam quando o KGet abre de novo; a pergunta avisa quando um deles precisa que o link seja adicionado outra
  vez, porque os dados de login não são guardados.
- **App do macOS, o serviço da fila de downloads:** Settings e o painel da barra de menus mostram se o serviço em
  segundo plano está rodando, a versão dele e se outro programa o iniciou, com um botão **Restart Queue**. Os downloads
  pausam e depois continuam. Depois de uma atualização do app, um serviço ainda na versão antiga reinicia sozinho
  quando foi o app que o iniciou e nada está baixando; nos outros casos, o KGet oferece reiniciar. Se outro programa
  o iniciou, o KGet pergunta antes.
- **App do macOS, depois de uma atualização:** na primeira vez que uma versão nova abre, a janela avisa uma vez, com
  **What's New**. Em Settings > Downloads, as opções de arquivos compactados e de ISO agora ficam juntas em **After
  Download**, e caminhos longos não cortam mais os botões ao lado.
- **Os apps dizem por que um torrent está parado:** depois de 15 segundos sem dados, o card do app do Mac e do app para
  Windows/Linux mostra o motivo e há quanto tempo (nenhum peer encontrado, nenhum peer responde, esperando um peer), e a
  última velocidade não fica mais na tela. Diagnóstico de [Zaick99](https://github.com/Zaick99).

### Alterado
- **App de desktop (Windows e Linux):** os nomes dos botões agora são os mesmos do app do macOS (**Show in Folder**,
  **Download Again**, **Copy Error**), **History** fica na seção Library da barra lateral, e o texto pequeno está mais
  fácil de ler no tema claro.
- **A prévia de ZIP pode ser cancelada:** a nova função `preview_zip` da biblioteca para na hora
  quando o sinal de cancelar é ligado, mesmo se o servidor não responde. Usa a prévia que é
  contribuição de [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).
- **App do macOS, os downloads vão para a fila:** um download iniciado no app agora entra na fila do daemon, em
  segundo plano, com turbo, SHA-256, extração, qualidade de vídeo e torrent como antes. Três rodam ao mesmo tempo (dá
  para mudar) e continuam com a janela fechada. A lista e o progresso estão lá quando o app abre de novo. Se o nome do
  arquivo já existe, o novo é salvo como `nome (1)`.
- Se a fila não iniciar, não puder salvar na pasta escolhida ou tiver sido aberta por um `kget` sem suporte a torrent,
  o app baixa sozinho, como antes, e diz o motivo.
- **App de desktop (Windows e Linux):** sem o daemon, o app faz 8 downloads por vez e os outros esperam como Queued.
  Antes, todos rodavam ao mesmo tempo.
- **App do macOS, links na tela:** a lista de downloads, o histórico e o aviso da área de transferência mostram os
  links sem usuário e senha, e **Copy URL** copia assim. Os campos de texto continuam mostrando o que você digita.
- **Listas longas entram no daemon muito mais rápido:** um padrão de 1.000 links na interface de
  terminal entra na fila em alguns segundos, em vez de mais de um minuto, e cada link novo não demora
  mais que o anterior. No nosso teste em um Mac, 10.000 links levaram cerca de 15 segundos.
- **Um download que não pôde ser conferido avisa:** quando o arquivo de `--checksum-url` não pode ser lido,
  o erro agora diz o que aconteceu com o download: mantido sem conferir, ou descartado porque o arquivo que
  já existia voltou. Antes ele ficava na pasta sem nenhum aviso.
- **App do macOS:** os mesmos nomes do app de Windows e Linux (**Retry**, **Download Again**, **Remove**), os tamanhos
  usam a mesma base das velocidades (1 KB são 1024 bytes), então o Finder mostra números um pouco maiores, e uma
  fila que não funciona aparece antes do aviso de versão nova, o que deixa mais espaço para a lista.

### Corrigido
- **App de desktop (Windows e Linux):** nomes de arquivo em chinês, japonês, coreano, árabe e outras escritas não
  aparecem mais como quadrados; eles são desenhados com uma fonte do sistema. Alguns ícones que também eram quadrados
  saíram.
- **App de desktop (Windows e Linux):** os filtros do histórico têm largura para a leitura, os horários são os do seu
  fuso, e nomes longos não passam mais por cima do estado. A janela de login não fica mais da altura do app, o botão
  que desfaz o desligamento está sempre à vista, e nomes de links magnet mostram espaços e não "+".
- **`--glob` e `--batch` com muitas URLs terminadas no mesmo nome** começam na hora; escolher os
  nomes demorava mais a cada URL. No macOS e no Windows, nomes que só mudam em maiúsculas e
  minúsculas não dividem mais o mesmo arquivo.
- **`--preview-zip` em servidores que exigem `Referer`:** agora envia o mesmo `Referer` automático
  dos downloads (`optimization.auto_referer`; desligado com `--no-auto-referer`). O `Referer`
  automático é contribuição de [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **Dois downloads na fila com o mesmo nome de arquivo** não gravam mais no mesmo arquivo no daemon
  quando as regras inteligentes estão ligadas ou os nomes só mudam em maiúsculas e minúsculas.
- **App do macOS, Delete File Also** apaga só o arquivo que aquele download salvou. Antes, um download que não tinha
  terminado podia apagar um arquivo mais antigo com o mesmo nome.
- **O `kget update` mantém o app e os recursos que você escolheu.** Um `kget-gui` copiado à mão é
  reconhecido como o app, então a atualização dele é o novo `kget-gui`, e não o `kget` de linha de
  comando. Depois de um `cargo install`, a atualização mantém os recursos com que o KGet foi
  instalado, como `gui` ou `torrent-native`.
- **App de desktop (Windows e Linux), conteúdo cortado na borda direita:** o painel da URL era mais largo que a janela
  em qualquer tamanho; por isso **Download** e o campo SHA256 ficavam cortados, e **Tags** sumia na janela estreita. O
  painel agora cabe, e as opções passam para uma segunda linha quando preciso. Sem downloads, a mensagem volta a ficar
  no meio e mostra os cinco tipos de link. No card de um download, um nome longo não passa mais por baixo dos botões
  ([#100](https://github.com/davimf721/KGet/issues/100)).
- **App do macOS, link repetido:** adicionar de novo um link com senha que ainda está baixando não inicia mais um
  segundo download.
- **Um checksum que falha não custa mais o arquivo substituído:** quando um download substitui um
  arquivo e o checksum não confere, ou o arquivo de checksums não pode ser lido, o primeiro arquivo
  volta, também quando só o servidor informa o nome. Antes ele era perdido.
- **Downloads de mesmo nome:** dois links com o mesmo nome de arquivo, adicionados na interface de
  terminal ou no app de desktop antes de o primeiro terminar, gravavam no mesmo arquivo. Agora o
  segundo recebe um nome livre (`nome (1).ext`), como no daemon.
- **Uma pasta escrita de duas formas:** o mesmo acontecia, também no daemon, quando um download
  usava uma pasta e o outro um link simbólico para ela. O primeiro terminava com o conteúdo do outro.
- **Barra lateral em janela pequena (app de desktop, Windows e Linux):** no menor tamanho da janela, Rules & Tags e
  Settings ficavam embaixo do botão de tema e das opções seguintes. Agora as seções ficam mais próximas e rolam quando
  ainda assim não cabem.
- **`--max-peers` não fazia nada no cliente de torrent embutido:** agora limita os peers de cada torrent. Sem ele, o
  limite continua em 128. O `max_peers` de 50 que versões antigas gravaram no `config.json` não conta como escolha.
- **Peers de torrent por IPv6:** o cliente embutido agora aceita conexões também por IPv6, não só por IPv4.
- **Links magnet parados em 0%:** um peer que estava ocupado quando o KGet pedia a lista de arquivos nunca era
  consultado de novo, e o download esperava para sempre. Agora o KGet pergunta outra vez, até quatro vezes, e depois
  de 5 minutos sem resposta termina com um erro claro. Contribuição de [Zaick99](https://github.com/Zaick99).
- **Dois torrents ao mesmo tempo:** todo torrent queria a porta 6881, e o segundo falhava. Agora o KGet usa a primeira
  porta livre de 6881 a 6889 e, depois, qualquer uma livre. A porta escolhida nas configurações continua sendo a única
  usada. Contribuição de [Zaick99](https://github.com/Zaick99).
- **Torrents que param e não voltam:** quando um peer parava de enviar no meio, ou demorava mais de 10 segundos para
  responder, o download podia ficar em 0 B/s. Agora o KGet espera mais pela vez, conecta de novo quando é seguro e
  diz por que está esperando (`stall` no evento `torrent_stats` do `--jsonl`, e na interface de terminal).
  Diagnóstico de [Zaick99](https://github.com/Zaick99).
- **App de macOS, nome do arquivo:** quando um download começa com outro nome de arquivo, como
  `arquivo (1).zip`, porque o dele está ocupado, a lista mostra o arquivo certo na hora. Ela
  podia mostrar o arquivo do outro download até o novo pausar ou terminar.
- **App do macOS:** Esc na pergunta sobre remover um download agora só cancela; antes podia tirar o download da lista.
  Um erro longo pode ser lido inteiro (aponte para ele), selecionado e copiado (**Copy Error** no menu), o painel da
  barra de menus mostra o andamento de um checksum, e um download com falha no histórico não diz mais "Zero KB".
- **Um download podia substituir o arquivo de outro, também nas versões 1.8.0 a 1.9.3:** acontecia na fila em segundo
  plano, com dois links de mesmo nome de arquivo: pausar o primeiro, deixar o segundo terminar e retomar o primeiro,
  que era gravado por cima do arquivo do segundo. Se você fez isso, confira esses arquivos. Agora um download pausado
  guarda o seu nome, dois programas que adicionam downloads no mesmo instante nunca recebem o mesmo, e um download
  HTTP, FTP, SFTP ou WebDAV não mexe no arquivo que já está lá, a não ser que seja o seu ou que a substituição tenha
  sido pedida. Em uma fila salva por uma versão anterior, um download que encontra no disco um arquivo com o seu nome
  ganha outro nome. Um caso raro fica para a 1.10.1: um arquivo que outro programa cria com o mesmo nome quase no
  instante em que o KGet dá ao download o nome final ainda é substituído. Também pode ser substituído um arquivo
  gravado ali depois que o download começou, se o serviço em segundo plano for morto enquanto o download ainda está
  conectando.
- **Com uma regra inteligente que escolhe a pasta, um download turbo, FTP ou SFTP podia substituir um arquivo que já
  estava lá, também nas versões 1.8.0 a 1.9.3:** acontecia na fila em segundo plano, sem pausa nem falha, quando a
  pasta tinha um arquivo de mesmo nome. Com a soma de verificação errada, o arquivo antigo podia ser apagado. Se você
  usa regras que escolhem a pasta, confira esses arquivos. Agora o download ganha um nome livre, como `arquivo
  (1).zip`, como o download HTTP simples já fazia. O mesmo vale para um repetido salvo como link e para quem usa a
  biblioteca com `OverwritePolicy::Rename`.
- **Dois downloads de mesmo nome de arquivo ao mesmo tempo podiam misturar os dados, também nas versões 1.8.0 a
  1.9.3:** acontecia na fila em segundo plano, com uma regra inteligente que escolhe a pasta e downloads HTTP simples:
  os dois gravavam em um só arquivo parcial, então um terminava como concluído com o conteúdo errado e o outro
  falhava. Se você fez isso, baixe esses arquivos de novo. Agora a fila reserva o nome antes de gravar qualquer coisa,
  também quando é o servidor que o informa.
- **Um arquivo de FTP ou SFTP podia receber dados de outro, também nas versões 1.8.0 a 1.9.3:** quando um download era
  cancelado ou falhava no meio, outro de mesmo nome de arquivo, de outro servidor, podia continuar o arquivo parcial
  dele e terminar como concluído, com o conteúdo errado. Acontecia se o segundo fosse pausado, ou o serviço em segundo
  plano reiniciado, antes de ele começar; com uma regra inteligente que escolhe a pasta, podia acontecer sem pausa
  nenhuma. Se isso pode ter acontecido com você, compare a soma de verificação (checksum) do arquivo com a que o site
  publica, ou baixe-o de novo. Um download que ainda não gravou nada agora sempre começa do início, e um cancelado ou
  com falha guarda o seu nome enquanto o arquivo parcial existir.

### Segurança
- **Esconder segredos em links, nos apps:** uma opção em **Privacy**, ligada por padrão. Um download cujo link foi
  guardado sem o segredo fica marcado no histórico, e o **Download Again** diz por que precisa do link e oferece
  **Paste Link**. Depois da atualização, os apps dizem uma vez quantos links antigos foram limpos. Ligar a opção pede
  confirmação, porque limpa os links guardados na hora, sem volta.
- **Segredos em links ficam escondidos em tudo:** o KGet mostra e grava `***` no lugar de um token, assinatura, chave
  ou senha do link (`?token=...`, `?X-Amz-Signature=...`) em mensagens, eventos `--jsonl`, logs, títulos e no
  histórico. O download usa o link inteiro. Um link guardado assim não pode ser baixado de novo pelo histórico, por
  segurança: o KGet avisa, e você copia o link do site outra vez. A opção é `privacy.hide_link_secrets`, ligada por
  padrão.
- **Senhas digitadas no modo interativo não são gravadas:** o `repl_history.txt`, com os comandos para as setas do
  teclado, não guarda mais a senha nem o segredo de um link.
- **Linux, D-Bus:** com uma mensagem D-Bus malformada, outro programa do mesmo usuário podia cortar o acesso do KGet às
  senhas salvas no sistema, e o do app de desktop às notificações (RUSTSEC-2026-0724). Os dois usos agora têm uma versão
  corrigida da biblioteca `zbus`. O ícone da bandeja e o suporte a leitores de tela do app de desktop ainda esperam uma.

### Desenvolvimento
- **O CI não baixa mais os schemas do winget e do Scoop para conferir os manifestos:** eles ficam em
  `packaging/schemas/`, e uma queda do servidor de arquivos do GitHub não reprova o job.
  `scripts/package-schemas.sh` confere e atualiza os arquivos.
- O contrato em `tests/contract/` tem os eventos, campos e códigos de erro novos desta versão, e os testes agora falham
  quando um evento ou campo é adicionado ao `--jsonl` ou a um download da fila sem entrar na lista.
- `mobile/ios/run-device.sh`: compila o pequeno app de iPhone dos bindings, instala em um iPhone ligado por
  cabo, com um Apple ID gratuito, e diz em português o que falta. Agora com um projeto do Xcode.
- `mobile/ios`: o menor app de iPhone sobre os bindings do `kget-ffi`, com um script que o compila, baixa um
  arquivo no simulador de iOS e o compara. O README lista o que ainda falta nos bindings para um app de verdade.
- Testes de contrato para o `--jsonl` e o daemon: remover, renomear ou mudar o tipo de um campo ou método que os
  aplicativos usam agora faz os testes falharem; adicionar não. A lista fica em `tests/contract/`.
- A resposta `version` do daemon tem um campo novo, `torrent_native`.
- **JSONL e daemon:** o evento `saved` e um job nas respostas do daemon têm um campo novo, `kept_existing`: verdadeiro
  quando o arquivo já existia antes do job, que não baixou nada.
- O CI roda os testes unitários da feature `torrent-native` e falha se algum deles abrir algo com o sistema.
- **Atualizar o app aberto no Windows e no Linux:** `kget::app_update` agora funciona em todos os
  sistemas. `support()` diz se o app consegue atualizar esta instalação ou qual comando mostrar,
  `start()` faz a atualização com os mesmos eventos do macOS, e `last_result()` conta ao app que
  abre em seguida como ela terminou. Novos códigos de `error`: `update_no_permission`,
  `update_bad_checksum` e `update_no_pkexec`.
- O `release.sh` para quando o `SECURITY.md` não lista como suportada a versão que vai sair.
- Testes de contrato para as mensagens entre a extensão do navegador e o `kget native-host`; os testes da extensão usam
  a mesma lista, em `tests/contract/native-host-v1.json`.

### Notas de atualização
- **Leia antes de atualizar: os links antigos do histórico são limpos, e não tem volta.** Na primeira vez que esta
  versão abre o histórico, ela remove os segredos (tokens, assinaturas, chaves, senhas) dos links já guardados: no
  `history.db`, no `history.json.bak`, no `history.json.corrupt`, nos downloads concluídos e no log do daemon, e nos
  comandos digitados no modo interativo (`repl_history.txt`). O motivo é que quem lesse esses arquivos poderia usar os
  links. Um item antigo cujo link precisa do segredo não pode mais ser baixado de novo pelo histórico. Não fica cópia,
  porque ela teria os segredos. O KGet avisa uma vez quantos links limpou. **Os downloads que falharam ou foram
  cancelados também são limpos**, se estiverem só no histórico: termine-os antes de atualizar, ou copie os links.
  Links sem segredo e downloads que ainda estão em uma fila não mudam.
- **Para manter os links antigos, desligue a opção antes de atualizar.** Feche o KGet, pare o daemon
  (`kget daemon stop`) e coloque `"privacy": {"hide_link_secrets": false}` dentro das chaves de fora do `config.json`,
  com uma vírgula antes da próxima configuração (sem ela, o KGet ignora o arquivo inteiro). O arquivo fica em
  `~/Library/Application Support/kget/config.json` no macOS, `~/.config/kget/config.json` no Linux e
  `%APPDATA%\kget\config.json` no Windows; se não existir, crie com `{"privacy": {"hide_link_secrets": false}}`. Copie
  os nomes exatamente; se o KGet achar um nome parecido, ou este no lugar errado, não limpa nada até você corrigir.
  Atualize logo em seguida: o KGet 1.9 não conhece essa opção, e o `--save-config` ou o `config set` do modo interativo
  regravam o arquivo sem ela. Depois de atualizar, `kget config set privacy.hide_link_secrets false` faz o mesmo, mas só
  para os links novos.
- **Confira os seus arquivos se você usou a fila em segundo plano nas versões 1.8.0 a 1.9.3.** Nos casos
  abaixo, um arquivo podia ser perdido ou terminar com o conteúdo errado, e o KGet não avisava:
  - **Regras que escolhem a pasta:** um download turbo, FTP ou SFTP podia substituir um arquivo de mesmo nome que já
    estava nessa pasta, mesmo um que não veio do KGet. Com a soma de verificação errada, o arquivo antigo podia ser
    apagado.
  - **Regras que escolhem a pasta, dois downloads ao mesmo tempo:** dois downloads HTTP simples com o mesmo nome de
    arquivo podiam misturar os dados. Um terminava como concluído com o conteúdo errado, e o outro falhava.
  - **Um download pausado:** ao ser retomado, podia substituir o arquivo pronto de outro com o mesmo nome de arquivo.
  - **Um download FTP ou SFTP:** podia continuar o arquivo parcial de outro com o mesmo nome de arquivo que foi
    cancelado ou falhou, e terminar como concluído com o conteúdo errado. Acontecia se o download fosse pausado, ou o
    serviço em segundo plano reiniciado, antes de ele começar. Com regras que escolhem a pasta, podia acontecer sem
    pausa nenhuma.

  Esta versão corrige todos eles, mas não recupera nem conserta esses arquivos. Para conferir um arquivo, compare a
  soma de verificação (checksum) dele com a que o site publica, se houver; se não houver, ou se for diferente, baixe o
  arquivo de novo. Um arquivo que foi substituído só volta com um novo download ou um backup. Dois casos raros ficam
  para a 1.10.1. Um arquivo de mesmo nome ainda pode ser substituído se outro programa o criar quase no instante em que
  o KGet dá ao download o nome final, ou se ele for gravado ali depois que o download começou e o serviço em segundo
  plano for morto enquanto o download ainda está conectando. Os detalhes estão em Corrigido.
- **Regras que executam um comando:** o `{url}` agora vem com `***` no lugar do segredo do link. Um script que o usava
  para baixar o arquivo de novo precisa do link de outro lugar, ou da opção desligada.
- **Apps de desktop:** a 1.9.3 ainda não se atualiza pela própria janela, então instale esta versão à mão uma vez. No
  macOS, baixe o DMG e arraste o KGet para Aplicativos. No Windows e no Linux, baixe o arquivo do seu sistema ou rode
  `kget update`. As próximas versões chegam pela janela do app.
- **Daemon:** se você usa o `kget daemon`, reinicie-o depois de atualizar: `kget daemon stop` e depois `kget daemon`. Um
  daemon que ainda roda a 1.9 continua gravando links inteiros no histórico.
- **Biblioteca (quebra código):** `Config`, `TorrentConfig`, `BandwidthConfig`, `TorrentStats`, `JobInfo`,
  `HistoryEntry` e `cli::DoctorBandwidth` têm campos públicos novos, e o `JsonEvent::Saved` também (`kept_existing`).
  No `JobInfo`, o que diz qual arquivo o job pode substituir é o `replaces`; use `None` ao montá-lo à mão. Código que
  monta um deles campo a campo, ou que usa `Saved` em um `match` sem `..`, não compila mais. O `KgetError` tem uma
  variante nova, `LinkSecretRemoved`, e o `UpdateEvent` também, `UpdateReady`: um `match` neles sem um braço `_` também
  não compila mais.

## [1.9.3] - 2026-12-26

**Atualização de segurança: todos devem atualizar.** Ela corrige duas falhas, descritas em Segurança, abaixo:
o KGet mostrava e gravava a senha de uma URL como `https://usuario:senha@host/arquivo` (se você usou uma assim, troque
essa senha) e, com `--hf-cache`, um servidor malicioso podia criar ou apagar arquivos fora do cache.
No Windows com Scoop, vindo da 1.9.1 ou da 1.9.2, rode `scoop update kget` em vez de `kget update`.
Se você usa o `kget daemon`, reinicie-o depois de atualizar: `kget daemon stop` e então `kget daemon`.

### Corrigido
- **`kget update` com o Scoop:** a partir do PowerShell 7, ele dizia que a atualização seguia em uma janela nova, mas o
  Scoop parava ali com "Hash check failed!" e a versão antiga ficava. Na 1.9.1 e na 1.9.2, rode `scoop update kget`.
- **App de desktop (Linux e Windows):** um nome longo de arquivo ou pasta com acentos, ou em outro
  alfabeto, podia derrubar a janela. Agora o corte respeita os caracteres.
- **Modo interativo:** um comando desconhecido como `não`, ou Tab depois de um espaço inseparável,
  não derruba mais o `kget --interactive`.
- **Hugging Face:** um nome de revisão em outro alfabeto não derruba mais o
  download e, na biblioteca, `HfRef::parse` devolve um erro para um texto assim em vez de um panic.
- **Daemon:** uma mensagem de erro com um link logo depois de aspas curvas ou de uma letra acentuada
  fazia o daemon parar de salvar a fila, e os downloads seguintes se perdiam se ele fosse encerrado
  à força.

### Segurança
- **Senhas em URLs eram mostradas e gravadas:** o usuário e a senha de uma URL como
  `https://usuario:senha@host/arquivo` se repetiam nas mensagens de erro (um login recusado, por exemplo), no
  terminal, no `--jsonl`, nos erros do daemon e do histórico de downloads, no arquivo `.kget` de um download parcial e
  no progresso que o servidor MCP envia a um agente de IA. Agora ficam fora de tudo isso. Só afeta quem escreveu uma
  senha dentro de uma URL.
- **O que esta versão limpa:** o histórico de downloads (`history.db`), na primeira vez que é aberto, e os downloads
  concluídos da fila do daemon (`jobs.db`), quando o daemon inicia.
- **O que ela não consegue limpar:** logs e saídas de terminal salvos, o histórico do seu shell, backups, um histórico
  danificado guardado como `history.db.corrupt` e o que um agente de IA já recebeu. O arquivo `.kget` de um download
  parcial antigo só é limpo quando o download é retomado; se você desistiu dele, apague os arquivos `.part` e `.kget`.
  Itens na fila, pausados, com falha ou cancelados mantêm a senha em `jobs.db`, porque precisam dela para recomeçar;
  `kget queue cancel <id>` (se ainda não terminou) e `kget queue remove <id>` a apagam. Se uma senha sua esteve numa
  URL, troque-a.
- **`daemon.log` e `daemon.log.1` antigos:** também podem ter senhas, e esta versão não os limpa. Se você usou senha em
  URL com o daemon, pare-o, apague os dois arquivos e troque a senha.
- **Downloads não terminados do app de desktop (Linux e Windows):** os nomes e os textos de erro gravados em
  `gui-downloads.json` pela 1.9.0 à 1.9.2 podem ter uma senha. Eles são limpos quando a janela abre com o daemon
  desligado.
- **`--hf-cache` com um servidor malicioso:** o KGet usava o id de commit enviado pelo servidor do Hugging Face como
  nome de pasta, sem conferir. Um servidor malicioso podia fazer o KGet criar ou apagar arquivos fora do cache e, no
  Windows ou num sistema de arquivos sem links simbólicos, gravar um arquivo com o conteúdo que quisesse. Afeta da
  1.8.0 à 1.9.2, só com `--hf-cache` (ou `hf_cache` no daemon e na biblioteca), e pesa mais se `HF_ENDPOINT` ou
  `KGET_HF_ENDPOINT` aponta para um espelho que você não controla. Agora o id precisa ser um id de commit de verdade.

### Desenvolvimento
- O CI roda um `kget update` de verdade no Windows: da 1.9.1 para a última release, com um `kget.exe` solto, o `.msi` e
  o Scoop, tanto com a 1.9.1 publicada como com o código do pull request.

## [1.9.2] - 2026-12-25

### Adicionado
- **`Referer` automático:** downloads de arquivos por HTTP e HTTPS enviam a origem da URL
  (`scheme://host[:port]/`) como `Referer`, para espelhos que recusam pedidos sem ele. Um
  `Referer` informado com `-H` tem prioridade; `--no-auto-referer` ou
  `optimization.auto_referer: false` desativa o envio.
  Contribuição de [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).
- **Extensão do navegador, detecção de mídia:** desativada por padrão. Quando ativada (com
  acesso aos sites concedido), o popup lista os arquivos de vídeo e áudio da página com um
  botão de download que envia a página como referrer. Streams `blob:` não são listados.
  Contribuição de [yehia2amer](https://github.com/yehia2amer) ([#19](https://github.com/davimf721/KGet/pull/19)).
- **Padrões em URLs:** com `--glob`, `[01-10]`, `[a-z]`, `[1-9:2]` e `{us,eu}` em URLs http,
  https, ftp e sftp viram vários downloads, também em arquivos de `--batch`. Mais de 10000
  URLs é um erro antes de qualquer download; `\[` e `\{` representam colchetes e chaves literais.
  Contribuição de [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14)).
- **Prévia de ZIP:** `kget --preview-zip <URL|arquivo>` lista os arquivos de um ZIP, inclusive
  ZIP64, lendo apenas o diretório central (requisições HTTP `Range` para arquivos remotos).
  Com `--jsonl`, imprime um evento `zip_preview`.
  Contribuição de [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).

### Alterado
- **`kget update` pergunta antes de trocar um binário solto:** um `kget` copiado à mão só é
  trocado depois de uma confirmação no terminal. `--yes` (`-y`) pula a pergunta; sem terminal,
  ou com `--jsonl`, nada é trocado sem o `--yes`.

### Corrigido
- **O progresso do torrent não mostra mais 100% enquanto os arquivos são conferidos:** a barra,
  os eventos do `--jsonl` e a linha `PROGRESS:` ficam em 0%, com o status "Checking files...",
  até o download começar. No app de desktop, a barra podia ficar em 100% até o fim.
- **Erro claro quando o `-O` é um arquivo que já existe e há várias URLs** (`--glob`,
  `--batch`): diz qual é o arquivo e que ali o `-O` é uma pasta.
- **`--preview-zip` com servidores que respondem 416 ou 304:** arquivos pequenos em servidores
  como o WEBrick, que recusam um intervalo maior que o arquivo, também são listados.
- **Extensão do navegador, detecção de mídia:** o popup lê a lista de mídia detectada ao abrir e quando ela muda, e
  não mais a cada evento de progresso de um download. Um script de detecção registrado por outra versão da extensão
  agora é trocado.
- **Extensão do navegador:** o popup se reconecta quando o navegador encerra o script de segundo plano da extensão.

### Segurança
- **Um redirecionamento não revela mais a URL anterior:** quando um servidor mandava o download
  para outro host, esse host recebia a URL anterior inteira como `Referer`, mesmo com um token
  na query. Agora recebe no máximo a origem (`scheme://host[:port]/`), inclusive de um `Referer`
  informado com `-H`, e nada quando o redirecionamento vai de `https` para `http`.

### Desenvolvimento
- O workflow de release atualiza sozinho o bucket do Scoop (`davimf721/scoop-kget`) depois da release no GitHub, como o
  tap do Homebrew. Ele precisa do segredo `SCOOP_BUCKET_TOKEN` (veja `packaging/README.md`); sem ele, o passo é pulado
  com um aviso.
- O CI e o workflow de release baixam os contêineres do Ubuntu 22.04 e do Arch Linux de `mirror.gcr.io`, o cache do
  Docker Hub mantido pelo Google (mesmos digests), em vez de `public.ecr.aws`, cuja cota para downloads anônimos fazia
  jobs falharem com "Data limit exceeded".

## [1.9.1] - 2026-12-18

### Adicionado
- **`kget update`:** atualiza o KGet do jeito que ele foi instalado. Homebrew, Scoop e `cargo install` rodam a
  própria atualização; o winget é usado quando tem o pacote, senão o `.msi` é baixado e aberto; o `.deb` é instalado
  com `sudo apt-get`; um AppImage, o app do macOS e um binário copiado à mão são trocados no lugar, e a versão antiga
  é apagada. Todo arquivo baixado é conferido antes contra o `SHA256SUMS` da release. `kget update --check` só mostra
  o que faria; `--jsonl` emite eventos. Uma cópia que ele não instalou (um build em `target/`, Nix, um pacote rpm, o
  Scoop global, um `kget` dentro do AppImage ou do app de outro programa) fica como está, com o que rodar no lugar.
- **Instalar no Windows com o Scoop:** `scoop bucket add kget https://github.com/davimf721/scoop-kget` e depois
  `scoop install kget` instalam o comando `kget` e o app de desktop (menu Iniciar, em Scoop Apps). Os links
  `kget://` não são registrados. Um pacote do winget (`winget install davimf721.KGet`, o MSI com os links `kget://`)
  está em revisão em microsoft/winget-pkgs#509773.

### Alterado
- **Escolha de arquivos do torrent:** o README e o guia do app explicam por que um arquivo deixado de fora com
  `--select` (ou **Choose files...**) ainda pode aparecer com o tamanho cheio: a peça que ele divide com um arquivo
  escolhido é gravada nele. Ele ocupa só essa peça no disco em APFS, ext4, Btrfs e NTFS, e o tamanho cheio em exFAT,
  FAT32 ou HFS+.

### Corrigido
- **Vídeos pelo app do macOS:** aberto pelo Finder, o app achava o yt-dlp mas não o ffmpeg, então o vídeo vinha em
  dois arquivos (imagem e som) e o KGet informava um arquivo que não existia. Agora o KGet procura o ffmpeg na pasta
  do yt-dlp e nos mesmos lugares do yt-dlp, e o repassa. Sem ffmpeg, baixa um formato que vem num arquivo só e
  avisa, e o `kget --doctor` mostra onde está o ffmpeg. Um download que informa um arquivo inexistente agora falha
  com o motivo.
- **Aviso da instalação pelo Scoop:** dizia que a extensão de navegador usa links `kget://`. A extensão usa native
  messaging; o aviso agora manda rodar `kget native-host install` para ela.
- **Torrents:** o cliente embutido podia dizer "Download complete" antes de baixar qualquer coisa, logo depois de
  conferir os arquivos que já estavam no disco, deixando vazios os arquivos escolhidos. Agora um torrent só conta como
  concluído quando o librqbit passou dessa conferência e os arquivos escolhidos estão completos.

## [1.9.0] - 2026-12-17

### Adicionado
- **App de desktop para Linux e Windows em todo release:** `kget-<versão>-linux-x64-gui` (com um `.tar.gz`) e
  `kget-<versão>-windows-x64-gui.exe` (com um `.zip`). É um executável separado, `kget-gui`, então os downloads da CLI
  continuam do mesmo tamanho. No Windows ele abre sem janela de console. A versão de Linux roda no Ubuntu 22.04,
  Debian 12 ou mais novos (x86_64, X11 ou Wayland); o seletor de pastas usa o xdg-desktop-portal (ou o `zenity`), e as
  caixas de erro precisam do `zenity`.
- `kget-gui <url>` abre com a URL já preenchida, o que também vale para soltar um arquivo sobre o app. Erros na
  abertura, inclusive um argumento inválido, aparecem numa caixa de diálogo.
- Compilar com `--features gui` agora também gera o `kget-gui`; `kget --gui` continua funcionando.
- **Instalador para Windows:** `KGet-<versão>-windows-x64.msi` instala o KGet em Arquivos de Programas com atalho no
  menu Iniciar, adiciona o `kget` ao PATH (opcional, ligado por padrão), registra os links `kget://` e se desinstala
  por Aplicativos instalados. Ainda não tem assinatura digital, então o SmartScreen pode pedir confirmação.
- O `kget-gui` aceita links `kget://download?url=<URL codificada>` e `kget://host/caminho`, os mesmos que o app do
  macOS lê, e preenche a URL para a qual eles apontam.
- **Pacotes de Linux em todo release:** `KGet-<versão>-x86_64.AppImage` roda em qualquer distribuição x86_64 com glibc
  2.35 ou mais nova (basta `chmod +x` e abrir), e `kget_<versão>_amd64.deb` instala o `kget` e o `kget-gui` no
  Debian 12, Ubuntu 22.04 e mais novos, com entrada no menu de apps, o ícone do KGet e os links `kget://`. O `.deb`
  declara as bibliotecas que o app carrega (X11, Wayland, xkbcommon, OpenGL) e recomenda o `zenity`.
- **Ícone na bandeja para o app de desktop no Linux e no Windows:** o menu mostra quantos downloads estão ativos e
  oferece Open KGet, Pause All e Quit KGet; um clique com o botão esquerdo abre a janela. Downloads pausados mostram
  um botão Resume que continua do arquivo parcial.
- Fechar a janela deixa o KGet rodando na bandeja, e os downloads continuam. No Linux isso precisa de um host de
  bandeja (KDE, Xfce, Cinnamon, MATE e o GNOME do Ubuntu têm um); no GNOME sem a extensão AppIndicator, fechar a
  janela encerra o KGet como antes. A bandeja do Linux não precisa de GTK nem de libappindicator. O macOS não muda.
- **Notificações** quando um download termina ou falha, também com a janela fechada.
- **Um app só por usuário:** abrir o KGet de novo (menu, arquivo .desktop, um link) mostra a janela do app que já está
  aberto em vez de iniciar outro, e repassa a URL com que foi aberto.
- `kget-gui --doctor` mostra o mesmo diagnóstico que `kget --doctor`.
- **Baixar o KGet** no topo do README e das notas da release: uma linha por sistema com o arquivo certo (DMG do macOS,
  instalador do Windows, AppImage ou .deb do Linux, linha de comando) e como instalar. Cada release também traz
  `KGet-macOS.dmg`, `KGet-windows-x64.msi`, `KGet-x86_64.AppImage` e `kget_amd64.deb`, cópias sem a versão no nome,
  então os links do README (`releases/latest/download/...`) abrem sempre a última versão.
- **Downloads agendados na fila do daemon:** `kget queue add <url> --at "HH:MM"` (a próxima vez que o relógio marcar
  esse horário) ou `--at "2026-12-20 03:00"` (horário local). O daemon guarda o job e o inicia nesse horário, mesmo
  com o terminal fechado. O horário sobrevive a um reinício do daemon e o job nunca começa antes da hora. Se você
  cancelar o job antes do horário, ele nunca começa. `kget queue list` mostra os jobs agendados como `scheduled`, com
  o horário de início.
- Uma data completa no passado é recusada. Quando o horário agendado passa com o daemon parado, o job começa assim que
  o daemon volta.
- **Protocolo do daemon:** `submit` aceita `scheduled_at` (segundos Unix) e todo snapshot de job tem o campo
  `scheduled_at` (`null` quando não agendado). Um job à espera continua no estado `queued`, então os clientes
  existentes continuam funcionando. `submit` recusa um horário mais de 60 segundos no passado ou mais de um ano à
  frente.
- **MCP:** a ferramenta `download` aceita `start_at` (`HH:MM`, `YYYY-MM-DD HH:MM` ou RFC 3339) e os resultados de job
  incluem `scheduled_at`. O agendamento precisa do daemon: sem ele, `start_at` é recusado, porque o agendamento se
  perderia quando a sessão terminasse.
- **Perfis de banda por horário:** `bandwidth.profiles` no `config.json` define um limite global para a fila inteira
  por faixa de horário local, por exemplo 2 MiB/s das 08:00 às 18:00 e sem limite no resto do dia. Uma faixa pode
  passar da meia-noite (`23:00` a `06:00`). Quando faixas se sobrepõem, vale o menor limite. O daemon troca de faixa
  na hora, e os downloads em andamento mudam de velocidade sem reiniciar. Vale para HTTP(S) (também `-a`, `hf://` e
  `ollama://`), FTP e SFTP; torrents e yt-dlp não são limitados.
- **Modo rede limitada:** `kget queue throttle on` limita a fila inteira (256 KiB/s por padrão, ou `--limit 500K`),
  `kget queue throttle on --pause` pausa a fila, e `kget queue throttle off` retoma os jobs que ele pausou. O modo
  tem prioridade sobre os perfis e sobrevive a um reinício do daemon.
- `kget queue list` e `kget --doctor` mostram o perfil em vigor e o modo rede limitada. O `--doctor` também aponta
  horários inválidos nos perfis.
- **Protocolo do daemon:** novos métodos `throttle.get` e `throttle.set`. Um job pausado pelo modo rede limitada tem
  `metered_pause: true` no snapshot. Os métodos e campos existentes não mudam.
- `kget --via-daemon --at "HH:MM"` entrega o agendamento ao daemon em vez de esperar no terminal, então fechá-lo não
  perde mais o download. Ele continua acompanhando o job até o fim, com os mesmos códigos de saída; o primeiro Ctrl+C
  para de acompanhar e deixa o job agendado (`kget queue list`, `kget queue cancel <id>`).
- `kget --at` sem `--via-daemon` continua esperando no terminal; quando há um daemon rodando, mostra uma dica para
  usar `--via-daemon`.
- A interface de terminal (`kget tui`) mostra um job agendado como `scheduled`, com a hora de início na lista e nos
  detalhes.
- **kget-ffi:** `JobSnapshot` tem `scheduled_at`, então os apps nativos podem mostrar quando um job da fila começa.
- **App de desktop usa a fila do daemon:** quando o `kget daemon` está rodando, o app de desktop manda os downloads
  para ele, então eles continuam depois que a janela e o app fecham, e voltam à lista quando o app abre de novo
  (também os adicionados com `kget queue add`). Sem daemon, o app roda os downloads ele mesmo, como antes. A barra
  lateral diz qual está em uso, e o app avisa quando a pasta escolhida fica fora da pasta de downloads do daemon.
- **Downloads agendados no app de desktop:** o campo "Start" aceita `03:00` (a próxima vez que o relógio marcar esse
  horário) ou uma data e hora; o card mostra quando o download começa. Resume e Retry mantêm esse horário. Com
  daemon, o horário sobrevive a um reinício.
- **Banda no app de desktop:** a barra lateral mostra o limite em vigor, o perfil de horário e quando ele muda, e um
  botão "Metered network" (o daemon salva; sem daemon vale enquanto o app estiver aberto).
- **Aba de histórico no app de desktop:** busca e filtra o `history.db` com os mesmos filtros de `kget --history`
  (texto, status, ordem, tipo ou extensões, domínio, protocolo, tags, desde e até, ex.: `7d`), e cada entrada pode
  ser aberta, mostrada na pasta, baixada de novo ou removida do histórico (o arquivo fica).
- **App de desktop, soltar e colar:** soltar na janela um arquivo `.torrent`, `.meta4` ou `.metalink`, ou um arquivo
  de link (`.url`, `.desktop`, `.webloc` ou um arquivo de texto com um link), preenche o campo de URL. Ctrl+V em
  qualquer lugar fora de um campo de texto faz o mesmo com um link copiado. Soltar funciona no Windows e no Linux com
  X11. Links arrastados direto de um navegador não chegam no Linux nem no Windows, e no Wayland nenhum arquivo solto
  chega ao app (um limite da biblioteca de janelas); nesses casos use Ctrl+V ou o monitor da área de transferência.
- **Monitor da área de transferência no app de desktop:** "Suggest copied links" na barra lateral oferece baixar os
  links copiados enquanto o KGet está aberto. Vem desligado e é salvo como `gui.clipboard_monitor` na configuração.
- **Arquivos de torrent no app de desktop:** "Choose files..." sob o campo de URL de um link magnet ou `.torrent`
  lista os arquivos, numerados como o `kget --list-files` mostra, e baixa só os marcados (como `--select`). Um link
  magnet primeiro pede a lista ao enxame, o que pode demorar; Cancel interrompe.
- **Estatísticas do enxame no app de desktop:** o botão "Swarm" no card de um torrent mostra os peers (conectados,
  conectando, conhecidos), seeders e leechers, velocidade de download e upload, bytes baixados e enviados, razão e
  limites de seed, tempo de seed, arquivos selecionados e os trackers, até onde o cliente de torrent os informa.
- **Regras e tags no app de desktop:** uma aba "Rules & Tags" liga e desliga a organização e as regras embutidas, lista
  as regras inteligentes em ordem e as adiciona, edita, move, desativa e apaga, com as mesmas chaves e verificações do
  `kget --rules add`. Ela também testa para onde uma URL iria, como o `kget --rules test`. As mudanças são salvas no
  `config.json`, e um daemon em execução as usa nos próximos downloads. Um campo "Tags" adiciona tags a um download,
  como `--tag`.
- **JSONL para downloads pelo daemon:** `kget --via-daemon --jsonl` (com ou sem `--at`) agora imprime os eventos do
  download (`started`, `progress`, `saved`, `completed`, `error`, ...) no mesmo formato de um download local, mais
  dois eventos novos: `queued` (primeira linha, com o `job_id` do daemon e o `scheduled_at`) e `detached` (última
  linha quando o Ctrl+C para de acompanhar, com o `state` do job). Antes, não imprimia nada. O protocolo continua
  `"v":1`.
- **O daemon aplica mudanças na configuração sem reiniciar:** `kget daemon reload` faz o daemon em execução reler o
  `config.json` (regras, tags, limites de banda e perfis) para os jobs que ele iniciar dali em diante; os jobs em
  andamento continuam. O `kget --rules add/remove/enable/disable` e a aba Rules & Tags do app de desktop já fazem isso
  quando há um daemon rodando. Um `config.json` vazio ou que não pode ser lido é recusado e o daemon mantém as
  configurações atuais, e o `kget --rules` não salva mais por cima de um arquivo assim. Para clientes, o daemon tem um
  novo método `config.reload` (versão 1 do protocolo, aditivo).
- **O app de desktop aceita todo link que a CLI aceita:** `hf://`, `ollama://` e páginas de vídeo podem ser
  adicionados pelo formulário. Um link que o motor não consegue baixar agora falha no card com o motivo, em vez de
  ser recusado pelo formulário.
- **O app de desktop mostra o erro completo:** passar o mouse sobre o erro de um card mostra o texto inteiro, e um
  botão Copy error copia o erro.
- **Configurações no app de desktop:** uma aba Settings define o proxy (tipo, host, porta, usuário), o limite de
  velocidade, as conexões por download, a porta do torrent e a pasta de downloads. Elas são salvas no `config.json`,
  como o `kget --save-config` salva; a senha do proxy vai para o keychain do sistema, nunca para o arquivo. Salvar é
  recusado, e a aba recarrega, quando o `config.json` mudou fora do app desde que a aba o leu. Com o daemon, a aba
  avisa para reiniciá-lo para usar as novas configurações.
- O app de desktop lembra a pasta de downloads: a escolhida com Browse ou em Settings é salva como
  `gui.download_dir` e usada no próximo início. Sem ela, o app começa em `daemon.download_dir`, senão na pasta
  Downloads do sistema.
- **Downloads inacabados voltam no app de desktop:** quando os downloads rodam no app (sem daemon), os inacabados
  ficam em `gui-downloads.json` na pasta de configuração e voltam à lista no próximo início. Resume ou Retry
  continua cada um a partir do arquivo parcial. A lista nunca guarda senha, e os jobs do daemon ficam na fila do
  próprio daemon.
- **Login pelo app de desktop:** quando um servidor FTP, SFTP, WebDAV ou HTTP recusa o login, o app pede usuário e
  senha e começa o download de novo com eles. A senha pode ser salva no keychain do sistema, com o mesmo nome que o
  `kget --credentials add` usa, então as senhas salvas pela CLI também são oferecidas. Uma senha nova só é salva
  depois que o servidor a aceita.
- O `--jsonl` e o daemon informam o login recusado por um servidor FTP ou SFTP com o código de erro `auth_failed`
  (HTTP e WebDAV continuam com `http_401`).
- **App de desktop, quando a fila terminar:** com o daemon, a barra lateral mostra o que acontece quando a fila
  terminar, e **Change** escolhe nada, desligar, suspender ou um comando, uma vez ou sempre. Um desligamento ou uma
  suspensão em contagem aparece por cima de todas as abas com **Cancel**, e o app pede ao sistema para chamar a atenção
  para a janela.
- `DownloadCommand::SetWhenDone` e `DownloadCommand::CancelWhenDone`, respondidos com a nova
  `WorkerToGuiMessage::WhenDone` (enviada só com um daemon que tem a configuração).
- **Quando a fila terminar:** `kget queue when-done shutdown|sleep|command "<cmd>"|off` diz ao daemon o que fazer
  quando não sobrar download na fila, agendado, rodando ou pausado. Desligar e suspender esperam uma contagem de 60
  segundos que `kget queue when-done cancel` interrompe; o comando roda sem shell e é parado depois de 10 minutos. Por
  padrão vale uma vez (`--always` mantém), sobrevive a um reinício do daemon e aparece em `kget queue list`, na TUI e
  no `kget --doctor`. Quando o sistema recusa (sem permissão), o motivo vai para o `daemon.log`.
- O protocolo do daemon tem `when_done.get`, `when_done.set` e `when_done.cancel`, e o `JobSource` tem `when_done`,
  `set_when_done` e `cancel_when_done` para o app de desktop. O servidor MCP e a extensão do navegador não os
  oferecem.
- **App de desktop, aviso de versão nova:** quando sai um KGet mais novo, a barra de status diz "KGet X is available"
  e abre a página da release no navegador; **×** esconde o aviso até o próximo início. O app pergunta no máximo uma
  vez por dia, numa thread própria, e **Updates** em Settings desliga a consulta (`gui.check_updates`, ligado por
  padrão).
- **Aviso de versão nova:** `kget --check-update` diz se há uma versão nova do KGet, com o link da release; com
  `--jsonl` imprime um evento `update` (`current`, `latest`, `newer`, `url`). Consulta o GitHub pelo proxy configurado
  e desiste depois de 3 segundos; sem rede, termina na hora com uma mensagem clara e código de saída 1. O
  `kget --doctor` mostra a mesma linha. A linha de comando nunca consulta sozinha.
- Para o app de desktop, `kget::update::check_daily` consulta no máximo uma vez por dia (a última tentativa fica em
  `update-check.json` no diretório de config); `gui.check_updates` no `config.json` desliga.
- **App de desktop, comando de uma regra:** o formulário de Rules & Tags tem **Run** (o programa e os argumentos numa
  linha, com `{path}`, `{name}`, `{url}` e `{size}`, e uma prévia da lista que entendeu) e **Run time limit**,
  conferidos como no `kget --rules add`. O card do download diz quando o comando de uma regra rodou ou, em cor de
  aviso, por que ele falhou.
- `WorkerToGuiMessage::RuleCommand` leva o evento `rule_command` aos frontends.
- **Uma regra pode rodar um comando depois do download:** a ação `run` de uma regra inteligente (`"run": ["programa",
  "arg", ...]` no `config.json`, ou `kget --rules add ... 'run=programa {path}'`) roda um comando quando o arquivo é
  salvo, trocando `{path}`, `{name}`, `{url}` (sem credenciais) e `{size}` nos argumentos. Roda sem shell, sem stdin e
  com tempo limite (`run_timeout`, 600 segundos por padrão), pela linha de comando, pelo daemon e pelo app de
  desktop. Um código de saída diferente de zero é um aviso, nunca um download com falha; o resultado vira um evento
  `rule_command` no `--jsonl` e uma linha no log do daemon. Só o `config.json` define o comando: o servidor MCP, a
  extensão do navegador e o socket do daemon não podem. `kget --rules list` e `--doctor` mostram o comando.
- **Guia do app de desktop:** o `docs/DESKTOP.md` (também em português e espanhol) explica como instalar e usar o app
  de Linux e Windows: adicionar downloads, agendamento e banda, a bandeja, o histórico, torrents, regras, Settings,
  login em servidores, os downloads inacabados depois de reiniciar, o daemon e os links `kget://`. O README aponta
  para ele.
- **`kget --doctor --jsonl`:** o diagnóstico em uma linha JSON (`"event":"doctor"`), para scripts e ferramentas de
  suporte. As duas formas mostram o comando de uma regra como programa e número de argumentos, e o proxy sem a
  senha.

### Alterado
- A CLI `kget-<versão>-linux-x64` agora é compilada no Ubuntu 22.04 (glibc 2.35), como o app de desktop, e por isso
  também roda no Ubuntu 22.04 e no Debian 12.
- O banco da fila do daemon (`jobs.db`) passa para a versão 3 do esquema, com a coluna `scheduled_at` e a tabela
  `settings`. A atualização acontece sozinha no primeiro início e mantém os jobs da fila.
- Os comandos que falam com o daemon (`kget queue ...`, a TUI, o MCP e o app de desktop) falham em 10 segundos quando
  o daemon não responde (parado ou congelado), em vez de esperar para sempre. O app de desktop passa então a rodar ele
  mesmo os downloads novos.
- **Comandos que o KGet roda nunca sobrevivem a ele:** o comando `run` de uma regra e o comando da ação ao terminar a
  fila são parados, com tudo o que iniciaram, no tempo limite, quando o download é cancelado (o primeiro Ctrl+C) e
  quando o KGet sai (segundo Ctrl+C, parada do daemon ou fechamento do app; um grupo de processos no Linux e no
  macOS, um Job Object no Windows). Um
  visualizador que o comando deixa aberto depois de sair continua aberto e não segura nada: a saída vai para
  arquivos temporários, então o daemon não guarda uma thread por visualizador aberto.
- **App do macOS, links de outros apps:** um link `kget://`, um link `magnet:` ou WebDAV, ou um arquivo `.torrent`
  aberto com o KGet agora preenche a janela New Download e traz o app para a frente; o download começa quando você
  clica em Download, como no app de Linux e Windows. O app também passa o link ao `kget-bin` depois de todas as
  opções, e recusa um link que comece com `-`.
- **Comandos das regras:** `kget --rules add` avisa quando o programa do comando não é encontrado (em geral um caminho
  com espaços sem aspas), e `rules add`, `--rules list` e `--doctor` dizem que o comando de uma regra só roda com
  `--organize` enquanto a organização está desligada.
- **Log do daemon:** o `daemon.log` registra quando cada job termina, falha (com o erro; as URLs perdem credenciais,
  query e fragmento) ou é cancelado.
- **Saída em texto do modo turbo (`-a`):** mostra só a barra de progresso e uma linha final, como o download simples.
  As linhas `PROGRESS:` e os detalhes de início (tamanho do arquivo, suporte a range, número de partes) saíram do
  stdout. Scripts que liam `PROGRESS:` devem usar `--jsonl`, cujos eventos `progress` e `status` não mudaram.

### Corrigido
- **Um segundo Ctrl+C não interrompe mais um salvamento.** Quando sai na hora (o app do Mac pausa com um sinal e
  cancela com um segundo), o KGet primeiro deixa terminar um salvamento do estado de retomada ou da configuração em
  andamento, por no máximo 2 s, então nenhum arquivo temporário fica para trás. O estado de retomada `.kget` já era
  substituído de forma atômica; no modo turbo (`-a`) os dados baixados e depois o estado agora são gravados no disco
  antes da troca, então depois de uma queda ou falta de energia o estado nunca conta bytes que o arquivo `.part`
  perdeu.
- Windows: o `kget-gui.exe` tem o ícone do KGet embutido, então o Explorer, a barra de tarefas e os atalhos não
  mostram mais o ícone genérico de programa. Os tamanhos do ícone abaixo de 256 px agora são BMP, como o Windows
  recomenda.
- **Pausar e cancelar param downloads FTP e SFTP no meio do arquivo.** Antes, só tinham efeito quando o arquivo
  terminava. Agora a transferência para em menos de um segundo (também quando um servidor FTP para de enviar, ou num
  link SFTP lento), o arquivo `.part` é mantido e retomar continua de onde parou. Ctrl+C na CLI agora cancela um
  download FTP ou SFTP de forma limpa, em vez de sair na hora.
- O app de desktop não fecha mais quando o erro de um download, o seu link ou um link copiado é longo e tem
  caracteres fora do ASCII (por exemplo um nome de arquivo acentuado) no ponto em que o texto é encurtado.
- `kget --via-daemon` sem `--at`: o primeiro Ctrl+C dizia "Stopping... partial data is kept", mas não fazia nada, e
  só um segundo Ctrl+C saía. Agora ele para de acompanhar na hora (saída 130), o download continua rodando no daemon,
  e a mensagem diz isso e mostra `kget queue list` e `kget queue cancel <id>`.
- App de desktop: fechar a janela (quando nenhuma bandeja mantém o KGet aberto) ou escolher Quit KGet na bandeja agora
  pergunta antes se houver downloads locais rodando, em vez de pará-los na hora. Com o daemon nada é perguntado,
  porque os downloads dele continuam.
- App de desktop: um link enviado ao app aberto (uma segunda abertura, um link `kget://`) agora mostra a aba
  Downloads com o link no campo de URL; a partir de History, Rules ou Settings ele ficava escondido.
- App de desktop: com o daemon, a aba Settings não pede mais para reiniciá-lo: salvar já faz ele reler o
  `config.json`. A pergunta ao sair agora diz que os downloads inacabados voltam à lista no próximo início.
- **FTP e SFTP conferem o `--sha256`:** o SHA-256 esperado era aceito sem conferência nos downloads FTP e SFTP (e em
  vídeos e modelos do Ollama): o download aparecia como verificado com o valor digitado, que ia para o histórico, e
  o `--dedupe` podia trocar o arquivo novo por um hard link para outro diferente que tinha esse hash. Agora o hash do
  arquivo é calculado e comparado, uma diferença falha e apaga o arquivo como no HTTP, e o histórico só guarda hashes
  calculados. Vale para a linha de comando, o app de desktop, o daemon e o servidor MCP.
- Uma diferença de checksum aparece com um evento `verified` (`"ok": false`) no `--jsonl`, não dois.
- Com `--no-clobber`, um arquivo que já existe fica como está: não é conferido com o `--sha256` (nem apagado), e
  nem os eventos nem o histórico dizem que ele tem um checksum conferido.
- **App do macOS, menu Compartilhar:** a Share Extension nunca estava no app. O build dela falhava (uma extensão
  começa em `NSExtensionMain`, não em `main`) e o erro ficava escondido, então "Compartilhar > KGet" faltava desde que
  foi criada. Agora ela é compilada, assinada com o App Sandbox (o macOS ignora uma extensão sem ele) e o app é
  assinado em volta dela, e uma falha para o build.
- **Dica de retomada:** depois do Ctrl+C, um download HTTP simples, WebDAV, FTP ou SFTP que recomeçaria do zero
  pede para rodar o mesmo comando com `-c`, em vez de prometer que o mesmo comando o retoma.
- **Saída fechada:** `kget --doctor`, `--history` e `--rules list` terminam sem erro quando a saída é fechada antes
  do fim (`| head`), em vez de travar com pânico.
- **Checksums:** uma verificação SHA-256 que falha não diz mais "Integrity check finished" antes do erro.
- **`kget queue list`:** a coluna ID fica alinhada com o cabeçalho.
- `kget mcp` sem `--root` agora deixa o agente gravar onde o daemon em execução salva os downloads, também quando o
  daemon foi iniciado com `kget daemon --download-dir`; antes, a pasta vinha do `config.json` (muitas vezes
  `~/Downloads`).
- `kget tui`: um job que espera a hora de começar não conta mais como ativo, e com o daemon o `q` sai na hora (os
  jobs continuam) em vez de dizer que eles serão pausados.
- O histórico guarda um arquivo `.torrent` ou `.meta4` local com o caminho absoluto, para que tentar de novo funcione
  de outra pasta.
- `-a` com um link WebDAV agora avisa que o turbo não é usado no WebDAV, em vez de ignorá-lo.
- App macOS: um link `kget://` aberto com o KGet já aberto agora vai para a janela aberta, em vez de abrir uma segunda.
- App macOS: Compartilhar > KGet no Safari abre o KGet com o link na tela New Download. Antes, a extensão lia só uma
  das formas em que um link compartilhado pode chegar, e fechava sem abrir nada.

### Desenvolvimento
- O CI e o workflow da release baixam seus containers (Ubuntu 22.04, e Arch Linux para a checagem do AUR) de
  `public.ecr.aws/docker/library/`, o espelho da AWS das imagens oficiais do Docker (mesmos digests), em vez do
  Docker Hub, cujo limite de pulls anônimos por IP fazia falhar os jobs do app desktop e dos pacotes Linux nos
  runners compartilhados.
- O CI gera um DMG de teste do app macOS em cada pull request que muda `macos-app/`, `src/` ou o build do app, e o
  guarda por 7 dias como o artefato `macos-dmg-test` do run: baixe na página Summary do run e teste a mudança sem
  compilar no Mac. Nada é publicado nem recebe tag. Os passos do build são os mesmos do DMG da release
  (`.github/actions/macos-dmg`).
- O CI compila o `kget-gui` no Linux e no Windows e confere se ele informa a versão.
- O CI gera o instalador do Windows, instala em modo silencioso, confere os arquivos, o atalho do menu Iniciar, o PATH
  e o registro do `kget://`, depois desinstala e confere que tudo saiu. A release faz a mesma checagem.
- O CI gera o `.deb` e o AppImage, instala o `.deb` num Ubuntu 22.04 limpo (arquivos, `desktop-file-validate`, o
  tratador de `kget://`, o `--version` dos dois programas, remoção) e roda o AppImage extraído. A release faz a mesma
  checagem antes de publicar.
- O CI roda os testes unitários do app de desktop no Linux e no Windows.
- O CI abre o app de desktop: no Linux sob Xvfb no container Ubuntu 22.04, no Windows com o OpenGL por software do
  Mesa. Confere que a janela "KGet Downloader" aparece, que o app continua rodando 5 segundos depois e que uma
  segunda execução passa para ele, e então o fecha. Antes, roda `--version` e `--doctor`.
- O workflow da release pode assinar o app macOS com um certificado Developer ID (hardened runtime, timestamp
  seguro) e notarizar e grampear (staple) o app e o DMG, com uma chave da API do App Store Connect. Só roda quando
  os cinco segredos `APPLE_*` do repositório existem e é pulado sem erro quando nenhum existe; o packaging/README.md
  lista os segredos e como obter cada um. Nenhum está definido ainda, então o DMG não muda.
- Novo módulo `kget::source`: o trait `JobSource` com `LocalSource` (um `JobManager` neste processo) e
  `DaemonSource` (a fila do daemon), movido da interface de terminal para que o app de desktop e frontends futuros o
  compartilhem. Acrescenta `submit_at`, `get`, `bandwidth`, `set_metered`, `download_dir`, `is_daemon`,
  `is_connected` e `connect_or_local`.
- **Mudança incompatível para quem usa `kget::app` como biblioteca:** `DownloadCommand` e `WorkerToGuiMessage`
  passam a ser `#[non_exhaustive]`, então um `match` precisa de um braço `_` (o que for adicionado depois não quebra
  de novo). `DownloadCommand::Start` tem o campo `scheduled_at`. Comandos novos: `Resume`, `Remove`, `SetMetered`.
  Mensagens novas: `Queued`, `Started`, `Attached`, `Removed`, `Forgotten`, `Backend`, `Bandwidth`, `Notice`.
  `WorkerToGuiMessage::job_id()` retorna `None` para mensagens sobre o app; `id()` retorna 0 para elas. Um job
  terminado fica na fila até o frontend mandar `Remove`.
- O `DaemonClient` desiste de um pedido em 10 segundos (`with_timeout` muda isso; `wait` soma o próprio prazo) com o
  novo código de erro do cliente `codes::TIMEOUT`. O fluxo de eventos não tem prazo.
- `kget::app`: `DownloadCommand::Start` tem o campo `options`, `StartOptions` (tags e opções de torrent). Ele é
  `#[non_exhaustive]`: monte-o a partir de `StartOptions::default()`, assim configurações adicionadas depois entram
  nele sem quebrar o código que monta `Start`. `StartOptions::of(&job)` as lê de volta de um job.
  `DownloadCommand::ConfigChanged` entrega um `config.json` alterado ao worker, pelo novo `JobSource::set_config`.
- **Fragmentos de changelog:** um pull request adiciona a sua entrada como `changelog.d/<card>.md`, em inglês,
  português e espanhol, em vez de editar os três CHANGELOGs, então entradas de PRs paralelos não entram mais em
  conflito. `scripts/changelog.py assemble X.Y.Z` as escreve nos CHANGELOGs ao preparar a release, o CI confere o
  formato, e o `release.sh --dry-run` mostra o resultado e recusa a release enquanto houver fragmentos esperando.
- O CI roda `cargo clippy --all-targets --features gui -- -D warnings` no job do app de desktop no Linux, então o
  código do app, inclusive a bandeja e o D-Bus que só existem no Linux, também passa pelo clippy.
- Toda release anexa `KGet-<versão>-package-manifests.tar.gz` com manifestos prontos para enviar ao winget (o MSI), ao
  Scoop (os executáveis do Windows) e ao AUR (`kget-bin`, a partir do .deb), preenchidos com as URLs e o SHA-256 da
  release pelo `scripts/package-manifests.py`. Nada é enviado automaticamente; o `packaging/README.md` descreve cada
  passo. O CI confere os manifestos contra os schemas do winget e do Scoop, roda o `winget validate` e, no Arch Linux,
  compila, confere (`namcap`) e instala o pacote do AUR.
- `./release.sh --rehearse` roda o workflow de release inteiro na branch atual sem publicar: todos os builds, pacotes
  e testes de instalador rodam, e um job final confere os arquivos que a release publicaria (nomes, `SHA256SUMS`,
  notas, manifestos dos gerenciadores de pacotes) contra o `scripts/release-files.sh`. Nenhum passo de tag, release no
  GitHub, crates.io ou Homebrew roda; os arquivos ficam como artefatos do workflow. Só o job que cria a release tem
  permissão de escrita.
- Os testes não abrem mais nada pelo sistema: um teste de link magnet abria o programa de torrent do sistema (o KGet.app
  num Mac) a cada `cargo test`. Toda chamada que abre um link, arquivo ou pasta pelo sistema passa agora por uma única
  checagem. `KGET_OPEN_COMMAND` substitui o abridor do sistema (`none`, `record:<arquivo>` para gravar o que seria
  aberto, `fail` ou `system`), e quando `KGET_TEST` está definida, o que o `.cargo/config.toml` faz para tudo que o
  cargo roda, o kget se recusa a abrir qualquer coisa a menos que `KGET_OPEN_COMMAND` permita.
- `Config::set_values` grava várias configurações no `config.json` de uma vez, todas ou nenhuma, mantendo as chaves
  que não conhece; `Config::gui_download_dir` dá a pasta em que o app de desktop começa.
- `kget::app`: `StartOptions::login` (um `Login` com usuário e senha) e a mensagem
  `WorkerToGuiMessage::LoginRequired`, enviada antes do `Error` de um download cujo servidor recusou o login.

### Notas de atualização
- Quem usa a biblioteca: o `KgetError` tem uma variante nova, `AuthFailed`. O `KgetError` não é
  `#[non_exhaustive]`, então um `match` sobre ele sem braço `_` deixa de compilar; acrescente um braço para
  `AuthFailed` (ou um braço `_`).

## [1.8.2] - 2026-12-15

### Corrigido
- No Windows, abrir um arquivo, pasta ou link (o comando `open` do REPL, o app de desktop, links magnet sem backend de
  torrent, a página web do Transmission) agora usa diretamente a API do shell do Windows em vez do `cmd.exe`, então
  nomes de arquivo com caracteres como `&`, `^` ou `%` abrem corretamente.

## [1.8.1] - 2026-12-14

Versão de manutenção: dependências atualizadas e um novo processo de release. Os recursos e o comportamento dos
downloads são os mesmos da 1.8.0.

### Alterado
- **Releases montadas e publicadas só pelo GitHub Actions:** os binários, o DMG do macOS, o pacote no crates.io e a
  fórmula do Homebrew saem todos da mesma execução do workflow.
- **Homebrew:** a fórmula agora fica só no tap. Instale com `brew install davimf721/kget/kget`.

### Segurança
- Atualizadas quatro dependências que tinham alertas de segurança publicados (RustSec): `libsqlite3-sys` (pelo
  `rusqlite`), `libz-sys`, `serde_json` e `url`. Não determinamos se o próprio KGet era afetado por eles.

### Desenvolvimento
- Builds de desenvolvimento ocupam menos disco: numa medição em um Mac Apple Silicon, o `target/` depois de
  `cargo build` foi de 1,5 GB para menos de 1 GB. Os backtraces ainda mostram arquivo e linha do código do KGet. Para
  inspecionar variáveis em um depurador, defina `CARGO_PROFILE_DEV_DEBUG=full`.
- `scripts/clean-space.sh` mostra quanto disco os builds ocupam e oferece apagá-los. Nada é apagado sem confirmação.
- Por padrão, `release.sh` não compila nada: confere se a `main` está pronta e inicia o workflow de release.
  `--local-build` gera os arquivos do macOS sem publicar. Enviar uma tag não inicia mais uma release, e o
  `build-cross.sh` foi removido.
- O CI confere o pacote do crates.io com `cargo publish --dry-run`.
- Documentação atualizada para a 1.8, incluindo os exemplos da biblioteca em português e espanhol que não compilavam
  mais.

### Notas de atualização
- **Biblioteca (possível quebra):** o `rusqlite` foi da 0.40 para a 0.41. Se o seu projeto usa a crate `Kget` junto com
  outra versão do `rusqlite`, o Cargo pode recusar o build, porque só uma versão de `libsqlite3-sys` pode ser linkada.
  Passe o seu projeto para o `rusqlite` 0.41.
- **Biblioteca:** o seu projeto tem o próprio `Cargo.lock`, então rode `cargo update` para receber também as versões
  novas de `libz-sys`, `serde_json` e `url`.

## [1.8.0] - 2026-10-23

### Adicionado
- **Download de modelos de IA (`hf://`, `ollama://`):** `kget hf://org/repo[@rev][/caminho]` baixa um modelo,
  dataset (`hf://datasets/…`) ou space (`hf://spaces/…`) do Hugging Face, e URLs `huggingface.co/…/resolve|blob|tree/…`
  também funcionam. Filtre arquivos com globs em `--include`/`--exclude`, escolha branch, tag ou commit com
  `--revision` e use `--hf-cache` para gravar no cache padrão do hub, para que o `transformers` reaproveite os
  arquivos. Arquivos LFS são verificados pelo SHA-256. O token vem de `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, do
  arquivo de token do `hf auth login` ou do chaveiro (`hf://token@huggingface.co`).
  `kget ollama://llama3.2:3b` baixa um modelo para o diretório de modelos do Ollama (`OLLAMA_MODELS`), para que o
  `ollama run` o encontre, e verifica o digest de cada blob. Com `-O <dir>`, salva arquivos comuns. Os dois baixam
  `-j` arquivos por vez com o motor turbo, e um download interrompido pula os arquivos que já estão completos.
- **Daemon e fila em segundo plano:** `kget daemon` (`--foreground`, `status`, `stop`) roda um serviço local de
  downloads com fila persistente (`jobs.db`): jobs não terminados continuam após reiniciar. Gerencie com
  `kget queue add|list|status|cancel|pause|resume|rm|watch`, ou envie um único download com `kget <url> --via-daemon`.
  Os clientes falam JSON-RPC 2.0 delimitado por linhas num socket Unix (TCP de loopback com token no Windows).
  Configure na nova seção `daemon` do `config.json`.
- **Servidor MCP para agentes de IA (`kget mcp`):** o Claude Code e outros clientes MCP podem baixar, acompanhar o
  progresso, pausar, retomar, cancelar, pesquisar o histórico, verificar checksums e ler a configuração (9 ferramentas).
  Registre com `claude mcp add kget -- kget mcp`. As gravações ficam restritas a `--root` (padrão: o diretório de
  downloads do daemon). Usa o daemon quando há um rodando (`--no-daemon`, `--start-daemon`).
- **Interface de terminal (`kget tui`):** telas de fila, detalhes e histórico em tela cheia. Adicione URLs,
  pause/retome, cancele, tente de novo, remova, abra arquivos e pesquise ou filtre o histórico pelo teclado. Usa o
  daemon quando há um rodando (`--daemon` inicia um, `--local` roda os downloads no próprio processo).
- **Extensão de navegador (`browser-extension/`):** extensão Manifest V3 para Chrome, Chromium, Edge, Brave e
  Firefox. Adiciona o menu de contexto "Download with KGet", um popup com progresso ao vivo, interceptação opcional
  dos downloads do navegador e envio opcional de cookies. `kget native-host install|uninstall [--browser …]
  [--extension-id …]` registra a ponte de native messaging com o daemon.
- **Regras inteligentes, tags e duplicados:** regras no `config.json` organizam downloads em pastas (`{category}`,
  `{domain}`, `{ext}`, `{protocol}`, `{date:%Y-%m}`), adicionam tags e definem conexões, limite de velocidade,
  extração ou checksum obrigatório. As regras podem casar por domínio, regex, glob, extensão, categoria, tipo MIME,
  tamanho ou protocolo, e a primeira que casar vence. Há pastas por categoria embutidas e opcionais. Gerencie as
  regras com `--rules list|test|add|remove|enable|disable` e aplique-as com `--organize`/`--no-organize`.
  `--rules suggest` sugere regras a partir do histórico; com `--ai`, consulta o Claude e envia só contagens
  agregadas, depois da sua confirmação.
  `--tag` grava tags no histórico. `--duplicates skip|ask|download|link` decide o que acontece quando uma URL já foi
  baixada. `--dedupe` troca conteúdo idêntico por um hard link.
- **Senhas salvas no chaveiro do sistema:** Chaves do macOS, Gerenciador de Credenciais do Windows ou Secret
  Service no Linux/BSD (feature `keychain`, ativa por padrão, Rust puro). Senhas de FTP, SFTP (senha e frase da
  chave), WebDAV e proxy são buscadas quando a URL tem usuário mas não tem senha. O KGet pergunta no terminal e
  oferece salvar a senha. `--save-credentials` salva sem perguntar. Gerencie as senhas com
  `--credentials list|status|add|delete` (também o comando `credentials` no REPL). `KGET_KEYCHAIN=off` desativa.
- **Busca no histórico:** `--history` filtra por `--status`, `--domain`, `--type`, `--protocol`, `--since`/`--until`
  (`7d`, `12h`, `today`, datas), `--search` e `--tag`. Ordena com `--sort newest|oldest|largest|smallest|name|fastest`,
  pagina com `--history-limit`/`--history-offset` e imprime JSON com `--json` (JSON Lines com `--jsonl`). O comando
  `history` do REPL aceita os mesmos filtros. As entradas agora registram protocolo, duração, velocidade média,
  resultado do checksum e tags.
- **Seleção de arquivos e seed de torrents:** `--list-files` lista o conteúdo numerado de um magnet link ou arquivo
  `.torrent`. `--select 1,3-5` e `--select-glob "*.mkv"` baixam só uma parte. `--seed-ratio 1.5` e `--seed-time 2h`
  continuam semeando depois (padrões: `torrent.seed_ratio` / `torrent.seed_time_secs`). As estatísticas do swarm
  (peers, seeders, velocidades, ratio, trackers) chegam como eventos `torrent_stats` e aparecem na TUI, na GUI egui
  e no app macOS. Seleção, listagem de arquivos e tempo de seed exigem o cliente nativo (`torrent-native`); o
  Transmission suporta a seleção e o ratio de seed.
- **HTTP/2, HTTP/3 e mirrors em paralelo:** `--http-version auto|1.1|2|3` (ou `optimization.http_version`) para
  downloads turbo. `auto` negocia HTTP/2 via ALPN. O HTTP/3 é experimental e exige um build com a feature `http3` e
  `RUSTFLAGS="--cfg reqwest_unstable"`. Downloads Metalink buscam chunks de todos os mirrors ao mesmo tempo e
  descartam os mirrors que falham.
- **Eventos JSONL** (ainda `"v":1`): `phase` (`verifying` com `algorithm`, ou `extracting`), `rule`, `duplicate` e
  `torrent_stats`. Entradas de `files` trazem `selected` quando há uma seleção.
- **Biblioteca:** `jobs::JobManager` (fila com concorrência limitada, pausar/retomar, `JobEvent`s por assinante),
  `runner::{DownloadJob, RunContext, Reporter, run_job}`, `queue::{HistoryQuery, HistoryStore, HistorySort}`,
  `credentials`, `hf`, `ollama`, `fetch`, `rules`, `dedupe`, `daemon::client::DaemonClient`, `http::HttpVersion`,
  `AdvancedDownloader::{set_mirrors, set_http_version}`, os métodos do builder `.include()`, `.exclude()`,
  `.revision()`, `.hf_cache()` e `.parallel_files()`, e `config::set_config_dir_override`. `JsonEvent`/`JobEvent`
  também implementam `Deserialize`.
- **App macOS:** lê o histórico via `kget --history --json`, mostra o estado "extraindo" e o algoritmo do checksum
  a partir dos eventos `phase`, e mostra um resumo do swarm do torrent.
- **Modo interativo (`kget -i`) agora cobre a CLI:** todas as flags de download (`--checksum`, `--checksum-url`,
  `--extract`, `-c`, `--no-clobber`, `-H`, `--retries`, `--timeout`, `--at`, `-j`, protocolos forçados) e
  `-l`/`-p` por download, sem salvar. Novos comandos: `batch`, `info`, `retry`, `open`, `reveal`,
  `checksum`, `verify`, `extract`, `doctor`, `cd`/`pwd`, `set` (padrões da sessão), `history N|failed|completed|search|clear`,
  `config path|reset`, `version`, `help <tópico>`. Tab para completar, histórico salvo entre sessões,
  várias URLs por linha, e Ctrl+C para o download em andamento (mantendo o `.part`) em vez de ser ignorado.

### Alterado
- **Novo motor turbo:** as requisições de faixa agora rodam como tarefas tokio com reqwest assíncrono, em vez de um
  pool rayon de clientes bloqueantes. Uma conexão ociosa divide a faixa que terminaria por último (work stealing,
  até 512 KiB), e o HTTP/2 multiplexa as faixas em poucas conexões. O formato de retomada `.kget` não mudou.
- **O histórico fica em SQLite** (`history.db`, WAL, seguro com vários processos) em vez de `history.json`, e guarda
  as últimas 10.000 entradas. `--history` ganhou a coluna Size.
- Um caminho de download compartilhado (`kget::runner`) para a CLI, o modo batch, o REPL, a GUI egui, o daemon e o
  MCP. Credenciais salvas, eventos de fase e detalhes do histórico (duração, velocidade) funcionam igual em todos.
- `--save-config` guarda a senha do proxy no chaveiro do sistema. Ela continua nunca sendo gravada no `config.json`.
- No terminal, o KGet pergunta antes de baixar de novo uma URL cujo arquivo anterior ainda existe (escolha com
  `--duplicates`). Execuções não interativas baixam de novo, como antes.
- SIGTERM e SIGHUP param os downloads da CLI de forma limpa, como o Ctrl+C: os dados parciais ficam para retomar.
- `tokio` agora é uma dependência central. A feature `async` só controla os helpers assíncronos do builder.
- As features padrão agora são `keychain` e `tui`.

### Corrigido
- Retomar um download simples depois que o arquivo remoto mudou podia emendar bytes antigos e novos. O KGet agora
  salva os validadores em `<arquivo>.kget`, envia `If-Range` e reinicia quando o arquivo mudou.
- Um download simples que retoma um `.part` do modo turbo agora confia só no prefixo completo.
- Erros de escrita (disco cheio, cota, arquivo grande demais) eram repetidos com um offset dessincronizado. Agora o
  download falha na hora e mantém o arquivo parcial para `-c`.
- Um estado `.kget` corrompido ou inconsistente (chunks sobrepostos ou fora de ordem) é rejeitado em vez de usado.
- Quando um servidor responde à faixa de um chunk com `200` ou `416`, o KGet agora tenta outro mirror ou reinicia o
  download como fluxo único em vez de falhar.
- Retomar (`-c`) num servidor que ignora `Range` e reenvia o arquivo inteiro travava builds de debug
  e quebrava o limite de velocidade nos builds de release.
- `sanitize_filename` podia deixar pontos ou espaços no final depois de truncar (`. . a`).
- O parser de arquivos de checksum entrava em pânico com linhas como `) (` e aceitava hashes não hexadecimais.
- Um download com falha ou cancelado salvo com `-O arquivo` fica registrado com esse nome, para poder ser retomado.

### Segurança
- A extração de arquivos agora acontece num diretório temporário irmão e rejeita todos os links simbólicos antes de
  publicar arquivos, impedindo que um arquivo extraído redirecione um download posterior para fora do diretório permitido.
- URLs FTP rejeitam CR/LF em credenciais e caminhos decodificados antes que cheguem à camada de comandos FTP.
- `ProxyConfig` nunca serializa a senha do proxy e a oculta na saída de `Debug`. Senhas nunca aparecem no
  `config.json`, no histórico, nos logs ou nos eventos JSONL.
- Daemon: o socket Unix tem modo `0600` num diretório `0700`. O modo TCP só aceita loopback, com um token de 256 bits
  num arquivo acessível só ao dono. As requisições têm limite de 1 MiB, e cabeçalhos e URLs são validados. As saídas
  ficam dentro do diretório de downloads (sem `..`, fugas por symlink ou nomes aninhados), a menos que
  `daemon.allow_outside_download_dir` esteja ativo. Segredos são ocultados nas respostas e no `daemon.log`.
- MCP: toda gravação, e todo arquivo lido por `verify_checksum`, fica restrito a `--root`.
- Host nativo: confere a extensão chamadora em `allowed_origins.json`, repassa só nomes de arquivo e remove
  `Cookie`/`Authorization`/`Proxy-Authorization`, a menos que os cookies estejam ativados. Aceita só links
  http(s), ftp(s) e magnet, e `open` recusa executáveis.
- Tokens do Hugging Face nunca vão para os logs e são descartados em redirecionamentos para outro host.

### Desenvolvimento
- Workspace Cargo com `crates/kget-ffi`: bindings UniFFI 0.32 (Swift, Kotlin) sobre o `JobManager` (`KgetEngine`,
  listener de eventos). `scripts/gen-bindings.sh`, `scripts/build-xcframework.sh` e `scripts/swift-smoke-test.sh`
  geram e testam os bindings. `default-members = ["."]` mantém os comandos `cargo` simples no pacote `Kget`.
- Novas suítes de teste: `job_manager_tests`, `history_tests`, `robustness_tests`, `fuzz_regressions`, `model_tests`,
  `model_env_tests`, `smart_rules_tests`, `daemon_tests`, `mcp_tests`, `native_host_tests`, `bench_turbo` (benchmark
  ignorado por padrão), testes do engine do `kget-ffi` e a suíte `node --test` da extensão.
- `fuzz/`: crate cargo-fuzz com 12 alvos sobre `kget::fuzz_api`. A CI ganhou um job rápido de fuzz e um job FFI no
  macOS (bindings e um smoke test em Swift).
- Variáveis para testes: `KGET_HF_ENDPOINT`, `KGET_OLLAMA_REGISTRY`, `KGET_KEYCHAIN=mock`, `KGET_RUNTIME_DIR`,
  `KGET_DAEMON_TRANSPORT=tcp`, `KGET_NATIVE_HOST_DIR`, `KGET_ANTHROPIC_BASE_URL`.

### Notas de atualização
- **Histórico:** a primeira execução importa o `history.json` para o `history.db` e mantém o arquivo antigo como
  `history.json.bak`. Um banco ilegível é movido para `history.db.corrupt`. Binários `kget` antigos continuam lendo
  o `history.json` e não veem as entradas novas. O app macOS volta a ler o `history.json` com um binário antigo.
- **Configuração:** novos campos opcionais, todos com padrão, então arquivos existentes carregam sem mudanças:
  `rules_enabled` (`false`), `builtin_rules` (`true`), `organize_dir`, `rules`,
  `daemon.{download_dir, allow_outside_download_dir, max_concurrent}`, `optimization.http_version` e
  `torrent.{seed_ratio, seed_time_secs}`.
- **Biblioteca (pode quebrar):** `http::ClientOptions` tem o novo campo público `http_version`, então adicione
  `..Default::default()` aos literais. Matches exaustivos precisam de novos braços: `Protocol::{HuggingFace, Ollama}`,
  `JsonEvent::{Phase, Rule, Duplicate, TorrentStats}` e `WorkerToGuiMessage::TorrentStats`. `FileEntry` tem o novo
  campo `selected`. `app::JobId` agora é um re-export de `jobs::JobId` (continua `u64`).
- **Features:** `keychain` e `tui` vêm ativas por padrão (`--no-default-features` compila sem elas). `http3` é
  experimental e exige `RUSTFLAGS="--cfg reqwest_unstable"`. `async` agora só ativa `download_async()` /
  `download_all_async()`.
- **Consumidores de JSONL:** o protocolo continua `"v":1`. Ignore tipos de evento e campos que você não conhece.

## [1.7.1] - 2026-10-18

### Corrigido
- **O modo turbo podia gerar arquivos corrompidos em silêncio:** retomar um download paralelo interrompido
  (incluindo Cancelar → Tentar novamente no app macOS e as novas tentativas automáticas do `kget::builder`)
  tratava o arquivo pré-alocado como completo, e chunks cortados pelo servidor eram aceitos como completos.
  Agora os downloads usam `<arquivo>.part` + um estado de retomada `<arquivo>.kget` validado contra o servidor
  (tamanho, `ETag`, `Last-Modified`); todo chunk precisa estar completo e as novas tentativas continuam do byte exato.
  O número de conexões não é mais limitado pelo número de núcleos da CPU.
- **Flags da CLI eram gravadas para sempre no `config.json`** (`--proxy`, `--proxy-pass`, `-l`, `--no-cache`, flags de torrent).
  Agora valem só para a execução atual; use `--save-config` para gravá-las (a senha do proxy nunca é gravada).
  Se você usou `-l`/`--proxy` antes, rode `kget --save-config` sem elas ou apague o `config.json`.
- **Proxy HTTP não cobria downloads HTTPS e SOCKS5 não funcionava;** proxies inválidos eram ignorados em silêncio.
- **O app macOS não encontrava o yt-dlp instalado pelo Homebrew** quando aberto pelo Dock/Finder.
- **O app macOS marcava vídeos baixados como "Falhou"** e não mostrava progresso do yt-dlp.
- O yt-dlp podia travar quando escrevia muitos avisos (stderr nunca era lido); a mensagem de erro dele agora aparece.
- `--sha256` era ignorado no modo quiet/biblioteca e quando o servidor não suportava Range.
- O download simples não deixa mais um arquivo truncado com o nome final; corpos menores que o `Content-Length`
  são retomados com `Range`; HTTP 429/5xx respeitam `Retry-After`.
- Respostas brotli eram descomprimidas, alterando o arquivo salvo.
- `cargo test`, `examples/lib_usage.rs` e 10 doctests não compilavam.
- Rodar a suíte de testes alterava a configuração real do usuário (`KGET_CONFIG_DIR` agora é respeitado).
- O histórico podia ser apagado ou perder entradas com downloads simultâneos; credenciais nas URLs não são mais gravadas.
- Um `config.json` antigo ou parcial não impede mais o KGet de iniciar; o arquivo é gravado de forma atômica com permissão `0600`.
- URLs FTP/SFTP/WebDAV/Metalink/torrent são detectadas pelo esquema; caminhos e credenciais com `%xx` são decodificados;
  FTP funciona sem `SIZE`, tem timeouts e retomada; SFTP tem timeouts, usa `sftp.key_path`, aceita `/~/` e grava hosts novos no `known_hosts`.
- Manifestos Metalink 3.x agora são lidos; SHA-512/MD5 e `<size>` são verificados; `~` é expandido.
- Modo batch: concorrência limitada (`-j`), nomes únicos e todas as flags/protocolos respeitados.
- O `kget::builder` não repete mais 404/403, e a velocidade média é calculada corretamente.
- A saída JSONL não é mais misturada com texto e tem limite de frequência.
- O torrent nativo respeita `--torrent-port`, `--no-dht`, pode ser cancelado e o ETA está correto.
- Transmission: sem o limite de 30 minutos e sem abrir o navegador sem pedir.
- GUI egui: downloads simultâneos não compartilham mais progresso nem cancelamento.
- Modo interativo: `~` é expandido, caminhos com espaço entre aspas funcionam, colar uma URL inicia o download.
- macOS: a Share Extension não corta mais URLs com `&`; `webdav://` é aceito; o `kget` do Homebrew no Apple Silicon
  é encontrado; corrida de dados corrigida; saída lida por linha; uma URL concluída pode ser baixada de novo.

### Adicionado
- `-c/--continue`, `--no-clobber`, `--retries`, `--timeout`, `-j/--jobs`, `--batch -` (stdin), `--save-config`, `--doctor`.
- `--checksum <alg>:<hex>` e `--checksum-url <url>`; arquivos de checksum só com o hash.
- `KGET_YTDLP_PATH`, `ytdlp_path` no `config.json` e campo "yt-dlp path" + painel de diagnóstico nas configurações do app macOS.
- Pausar/Retomar no app macOS.
- Protocolo JSONL versionado (`"v":1`) para todos os protocolos; o app macOS passou a usá-lo.
- Arquivos `.torrent` (locais e URLs) com o cliente nativo.
- CI no GitHub Actions (Linux, macOS, Windows) e workflow de release que gera todos os binários, publica no crates.io e atualiza o tap do Homebrew.

### Removido / Obsoleto
- Código de cache/compressão não utilizado do `Optimizer` (obsoleto, sem efeito); `--no-cache` oculto.
- Dependências não usadas removidas; `tokio` só é compilado com as features `async`/torrent.

## [1.7.0] - 2026-05-24

### Adicionado
- **Download em lote (`--batch urls.txt`):** baixa múltiplos arquivos em paralelo a partir de um arquivo de texto simples — uma URL por linha, linhas iniciadas com `#` são ignoradas. Todas as URLs executam concorrentemente via threads do SO. Status `[OK]`/`[FAIL]` por URL; resumo ao final.
- **Aba de histórico no app macOS:** novo item "History" na sidebar lê o `history.json` persistente gerado pela CLI Rust. Exibe todos os downloads com data, tamanho e badge de status. Passe o cursor sobre uma linha para revelar o botão de re-download.
- **Drag-and-drop de URLs na janela macOS:** arraste qualquer link HTTP/HTTPS/FTP/magnet do Safari, Chrome ou qualquer app e solte na janela do KGet. Um overlay azul translúcido aparece durante o hover; ao soltar, a URL cai na barra de entrada pronta para iniciar.
- **Monitor de clipboard no app macOS:** o app monitora o clipboard a cada 1,5 s. Quando uma nova URL HTTP, HTTPS, FTP, SFTP ou magnet é detectada, um banner dispensável aparece com um botão "Download" de um clique. O banner é suprimido se a URL já estiver na lista atual.
- **Headers HTTP customizados (`-H "Nome: Valor"`):** passe uma ou mais flags `-H` para injetar headers arbitrários em downloads simples e turbo. Múltiplos headers podem ser empilhados. Funciona nos modos URL única, lote e interativo.
- **Sparkline de velocidade no app macOS:** cada linha de download ativo exibe um gráfico de velocidade em tempo real de 44×16pt que acumula as últimas 30 leituras de velocidade. Construído com SwiftUI `Path` + gradiente pelo novo componente `SparklineView`.
- **Auto-extração de arquivos:** `kget --extract` executa automaticamente `unzip`, `tar` ou `7z` no arquivo baixado quando a extensão é `.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.xz` ou `.7z`. Controlável pela nova opção "Auto-extrair arquivos" nas Configurações macOS → Downloads.
- **Agendamento de download (`--at "HH:MM"`):** adia um download CLI para um horário local específico. O processo dorme até o minuto alvo ser atingido, então inicia o download.
- **Integração yt-dlp (`--ytdlp`, auto-detectado):** se `yt-dlp` (ou `youtube-dl`) estiver instalado, URLs do YouTube, Vimeo, Twitch, TikTok, Instagram, Bilibili e 10+ outras plataformas são automaticamente roteadas por ele. Qualidade selecionável via `--quality best|1080p|720p|480p|360p|audio`.
- **Suporte WebDAV (`webdav://`, `webdavs://`):** novo adaptador `WebDavDownloader` em `src/webdav/mod.rs` converte `webdav://` → `http://` e `webdavs://` → `https://`, extrai credenciais embutidas e injeta header `Authorization: Basic`. Detectado automaticamente pelo scheme da URL; flag explícita `--webdav` também disponível.
- **Share Extension (`Compartilhar > KGet`):** a Share Extension macOS agora está completa. `ShareViewController` codifica a URL compartilhada como `kget://download?url=<encoded>` e abre o app principal. Compilada e embutida em `KGet.app/Contents/PlugIns/KGetShareExtension.appex` pelo `build-native-macos.sh`.
- **Overhaul da API pública da biblioteca (`src/builder.rs`, `src/error.rs`, `src/events.rs`, `src/checksum.rs`):**
  - **Padrão Builder** — `kget::builder(url)` e `kget::batch([...])` substituem argumentos posicionais. Métodos fluentes: `.output()`, `.connections()`, `.speed_limit()`, `.proxy()`, `.sha256/sha512/sha1/md5/blake3()`, `.verify_from()`, `.header()`, `.retry()`, `.range()`, `.quiet()`.
  - **Erros tipados** — enum `KgetError` (`Network`, `Io`, `ChecksumMismatch`, `Protocol`, `Cancelled`, `NotFound`, `SidecarError`, `Other`) com impls `From` para `reqwest::Error`, `std::io::Error` e `Box<dyn Error>`.
  - **Canal de eventos** — `.spawn()` retorna `(JoinHandle, Receiver<DownloadEvent>)` com variantes `Progress { percent, speed_bps, eta_secs }`, `Status`, `Completed`, `Error`.
  - **Métricas de download** — struct `DownloadResult` com `path`, `bytes_downloaded`, `avg_speed_bps`, `duration`, `connections_used`, `checksums`.
  - **Download em memória** — `.download_to_bytes() -> Vec<u8>` e `.download_to_reader() -> impl Read`.
  - **Checksums multi-algoritmo** — SHA-256, SHA-512, SHA-1 (crate `sha1`), MD5 (crate `md-5`), BLAKE3 (crate `blake3`). Enum `ChecksumAlgorithm` + `compute_checksum()` em `src/checksum.rs`.
  - **Retry configurável** — `RetryConfig { max_attempts, backoff: Backoff::Exponential { base_ms, max_ms }, retry_on_status }`.
  - **Lote com controle de concorrência** — `BatchBuilder::concurrency(n)` usa pool de threads Rayon; retorna `Vec<BatchResult>`.
  - **API Async** — `DownloadBuilder::download_async()` e `BatchBuilder::download_all_async()` com `--features async`. Ambos usam `tokio::task::spawn_blocking`.

### Corrigido
- **`AdvancedDownloader::new()` entrava em panic em falha de build do HTTP client** — tipo de retorno alterado de `Self` para `Result<Self, …>` para o erro ser propagado em vez de causar crash.
- **Throttle paralelo era por thread** — com N conexões e limite de 1 MB/s, o throughput real era N×1 MB/s. Substituído por `Arc<Mutex<TokenBucket>>` global compartilhado entre todos os workers rayon; a taxa agregada agora é limitada corretamente.
- **`file.set_len(total_size)` acontecia antes de confirmar suporte a ranges** — se o servidor retornasse 200 em vez de 206, o arquivo era pré-alocado e então sobrescrito por um download completo, produzindo resultado corrompido. A pré-alocação agora ocorre apenas quando `supports_range` é confirmado.
- **Prompt de integridade ISO lia do stdin em contexto de biblioteca/automação** — `AdvancedDownloader` agora tem campo `ResumePolicy` (`Ask` / `AlwaysResume` / `AlwaysRestart`). Chamadores da biblioteca definem `AlwaysResume` para evitar bloqueio.
- **Tipo MIME ISO errado** — `"application/x-iso9001"` (norma ISO 9001) corrigido para `"application/x-iso9660-image"`.
- **`verify_file_sha256` imprimia no stdout incondicionalmente** — todas as chamadas `println!` removidas; mensagens agora enviadas apenas via callback opcional.
- **Downloader simples tentava novamente em 404/403/410** — erros 4xx permanentes agora falham imediatamente; apenas respostas 5xx transitórias e erros de conexão são tentados novamente.
- **`validate_filename` era insuficiente** — agora também rejeita: bytes nulos (`\0`), sequências de path traversal (`..`), nomes de arquivo maiores que 255 bytes e nomes de dispositivos reservados do Windows (CON, PRN, AUX, NUL, COM1–COM9, LPT1–LPT9) — case-insensitive, com ou sem extensão.
- **`sftp/mod.rs`: `CheckResult::Failure` continuava silenciosamente** — o caso de erro interno do libssh2 agora retorna erro grave e aborta a conexão em vez de contornar a verificação de host-key.

### Alterado
- **App macOS SwiftUI — redesign completo:** layout `NavigationSplitView` com sidebar recolhível para navegação por filtros (Todos / Ativos / Concluídos / Com Falha com badges de contagem ao vivo); barra de entrada URL limpa com toggle Turbo inline; barra de progresso fina de 3px com animação shimmer substituindo a barra multi-segmento anterior; linhas de download com status dot, type badges (Turbo / ISO / Torrent) e ícones de ação compactos.
- **GUI egui (Linux/Windows) — redesign completo:** paleta de cores inspirada no Apple iOS adaptativa ao sistema; sidebar esquerda (180px) com navegação Library e badges de contagem por categoria; botão de toggle escuro/claro; barra de progresso fina de 3px com shimmer; cards de download com status dot, type badges, botões de ação limpos; sombras nos cards; barra de status com estatísticas ao vivo.
- **Tema egui agora é adaptativo ao sistema:** lê a preferência de escuro/claro do SO na inicialização; botão de override manual na sidebar.

## [1.6.3] - 2026-05-21

### Adicionado
- **Suporte a Metalink (`.meta4` / `.metalink`):** `kget --metalink arquivo.meta4` analisa o manifesto RFC 5854, tenta mirrors em ordem de prioridade e verifica SHA-256 após o download. Funciona na CLI (`--metalink`) e no modo interativo (`download --metalink`). Auto-detectado pela extensão do arquivo.
- **Histórico persistente de downloads:** todo download via CLI e modo interativo é gravado em `history.json` no diretório de configuração do SO. Consulte com `kget --history`; limpe com `kget --history-clear` (ou `--history-clear completed`). Modo interativo ganha os comandos `history`, `history clear` e `history clear completed`.

## [1.6.3] - 2026-05-10

### Adicionado
- **Eventos JSONL experimentais na CLI:** `--jsonl` emite eventos `started`, `progress`, `status`, `completed` e `error` para agentes, scripts e frontends futuros.
- **Filtros na GUI:** o app macOS e a GUI Rust agora filtram downloads por todos, ativos, concluídos e falhos/cancelados.
- **Mais ações de download:** macOS e GUI Rust expõem Copiar URL, Abrir Arquivo, Abrir Pasta e Copiar SHA256 quando houver checksum.
- **SHA256 esperado na GUI Rust:** a GUI Linux/Windows pode enviar um hash SHA256 esperado ao worker de download.

### Alterado
- **Configurações do macOS agora afetam comportamento real:** modo avançado por padrão, notificações e limite de velocidade são persistidos e aplicados a novos downloads.
- **Versão do macOS corrigida:** metadados do app/extensão usam 1.6.3 e labels visíveis leem a versão do bundle em vez de strings hardcoded.
- **Limites de velocidade agora regulam downloads HTTP:** downloads HTTP simples e avançados respeitam o limite em bytes/s configurado.

### Corrigido
- **Fallback de metadados no download avançado:** quando `HEAD` falha ou não retorna `Content-Length`, o KGet tenta `Range: bytes=0-0` antes de desistir.
- **Progresso correto ao retomar:** downloads avançados inicializam o progresso com o tamanho parcial existente em vez de recomeçar visualmente do zero.
- **Modo JSONL não mistura mais linhas humanas de progresso avançado na saída de máquina.**

## [1.6.2] - 2026-04-28

### Corrigido
- **Downloads SFTP completamente não funcionais.** A implementação anterior passava a string `sftp://…` inteira para `TcpStream::connect` e a usava como caminho remoto, causando falha imediata em toda chamada SFTP. O módulo foi totalmente reescrito:
  - A URL é parseada corretamente para extrair `host`, `porta`, `usuário` e `caminho remoto`.
  - Autenticação em ordem de prioridade: senha na URL → SSH agent ativo → arquivos de chave padrão (`~/.ssh/id_ed25519`, `~/.ssh/id_rsa`, `~/.ssh/id_ecdsa`).
  - Arquivo transmitido em chunks de 32 KB com barra de progresso em tempo real.
  - Mensagens de erro claras e acionáveis em cada ponto de falha.
- **Login anônimo FTP falhava quando a URL não continha usuário.** `url.username()` da crate `url` retorna string vazia `""` (não `None`) quando a URL não tem segmento de usuário. Passar `""` para `ftp.login()` fazia servidores FTP anônimos rejeitarem a conexão. O downloader agora usa `"anonymous"` como fallback.

### Adicionado
- **Modo interativo completamente implementado.** Anteriormente `kget --interactive` abria um REPL que apenas imprimia `"Would download: …"` sem realizar nenhum download. O modo agora está completo:
  - Banner de entrada com arte ASCII em fonte de blocos Unicode.
  - Editor de linha `rustyline` com histórico de comandos persistente.
  - `download [flags] <url>` — aciona o downloader correto conforme os flags:
    - Padrão: HTTP/HTTPS simples com retry e barra de progresso.
    - `-a` / `--advanced` / `--turbo`: `AdvancedDownloader` (paralelo com byte range, retomável).
    - `--ftp`: downloader FTP com fallback anônimo.
    - `--sftp`: downloader SFTP com autenticação SSH multi-método.
    - `--torrent` ou prefixo `magnet:?` detectado automaticamente: motor de torrent nativo.
    - Flags `-o <caminho>`, `-q` (silencioso), `--sha256 <hash>` suportados.
  - `config [show | set <chave> <valor>]`: lê e persiste configurações (`connections`, `speed-limit`, `compression`, `cache`).
  - Comandos `clear`, `version`, `help` / `?`; `get` e `dl` como apelidos de `download`.
  - Erros são impressos e o REPL continua — um download com falha nunca encerra a sessão.

### Alterado
- **Tratamento de erros em locks Mutex no `AdvancedDownloader`:** todas as chamadas `.unwrap()` em `Mutex::lock()` foram substituídas por `.expect("…")` com mensagens descritivas.
- **Limpeza da API pública do `Optimizer`:** removidos atributos `#[allow(dead_code)]` dos métodos públicos `compress`, `get_cached_file` e `cache_file`.

## [1.6.1] - 2026-04-27

### Adicionado
- O app macOS agora valida magnet links antes de criar o card de download.
- Downloads concluídos ganharam ações Abrir Arquivo e Abrir Pasta.
- Menu de contexto nos cards do macOS: Copiar URL, Abrir Pasta, Reiniciar e Remover.
- Atalhos no app macOS: `Cmd+V`, `Cmd+L`, `Esc` e `Delete`.
- Verificação de SHA256 esperado via CLI `--sha256 <hash>` e pela biblioteca com `DownloadOptions::expected_sha256`.
- Helper público `verify_file_sha256` para usuários da biblioteca.
- Notificações nativas de conclusão e falha na GUI Rust para Linux e Windows via `notify-rust`.

### Alterado
- URLs ou magnets duplicados agora focam o card existente no app macOS em vez de criar outro.
- Downloads avançados respeitam o limite de conexões do otimizador e rejeitam respostas inválidas de byte range.
- Documentação da biblioteca atualizada em inglês, português e espanhol para a API atual.

### Corrigido
- Magnet links inválidos são recusados antes de acionar o backend torrent.
- Mismatch de SHA256 agora falha o download em vez de apenas imprimir o hash calculado.

## [1.6.0] - 2026-02-28

### Adicionado
- **App Nativo macOS (SwiftUI):** Aplicativo macOS nativo completamente redesenhado com integração profunda ao sistema.
  - Manipuladores de esquema de URL (`kget://`, `magnet:`)
  - Associações de arquivo (`.torrent`)
  - Integração com barra de menu com ações rápidas
  - Suporte ao menu de Serviços do macOS
  - Notificações nativas
  - Instalador DMG arrasta-e-solta com guia visual (caixas, seta, texto de instrução)
- **GUI Multiplataforma Melhorada:** Grande reformulação visual para a GUI baseada em egui (Linux/Windows).
  - Lista de downloads com rastreamento de múltiplos downloads simultâneos
  - Badge TURBO para modo de downloads paralelos
  - Badge ISO para arquivos ISO com verificação automática de integridade
  - Barra de progresso multi-segmento mostrando conexões paralelas (C1, C2, C3, C4)
  - Barra de progresso de verificação com tema roxo e animação de escudo
  - Indicador de conexões (4x) para modo turbo
  - Exibição de velocidade e ETA em tempo real
  - Estado vazio com ícones de protocolo
  - Entrada de URL em linha única com controles integrados
  - Layout compacto com nomes de arquivos e URLs truncados
  - Dimensionamento e alinhamento adequados de botões
- **Melhorias Visuais:**
  - Tema escuro aprimorado com melhor contraste
  - Efeitos de brilho animados nas barras de progresso
  - Badges e ícones coloridos por status
  - Tipografia e espaçamento melhorados
  - Fundo do instalador DMG com tema escuro, caixas arredondadas, seta chevron e texto de instrução

### Alterado
- **Script de Build:** Agora fecha automaticamente instâncias do KGet em execução antes de compilar
- **Script de Build:** Compila o bundle do app em `/tmp` para evitar que atributos estendidos do iCloud interfiram na assinatura de código
- **Rastreamento de Progresso:** Removido limite artificial de 99%, agora mostra progresso preciso de 0-100%
- **Verificação SHA256:** Usa CommonCrypto nativo no macOS com progresso em tempo real
- **Progresso de Download Avançado:** Agora usa relatório de progresso via stdout em vez de monitoramento de tamanho de arquivo

### Corrigido
- Barra de progresso travando em 90% no modo de download avançado
- Barra de progresso "tremendo" (saltos erráticos) durante downloads avançados devido a conflito entre monitoramento de tamanho de arquivo e progresso via stdout
- Progresso de verificação não mostrando feedback até a conclusão
- Assinatura de código falhando no macOS devido ao iCloud adicionar atributos estendidos (`com.apple.FinderInfo`, `com.apple.provenance`)
- Ícones do instalador DMG desalinhados com as caixas de fundo

## [1.5.2] - 2025-12-19

### Adicionado
- **Manuseio Inteligente de ISO**: Detecção automática de arquivos `.iso` via URL e tipo MIME.
- **Prevenção de Corrupção**: Arquivos ISO agora ignoram camadas de descompressão/otimização para garantir integridade binária 1:1.
- **Verificação de Integridade**: Adicionada verificação opcional de checksum SHA256 ao final de downloads de ISO.

### Corrigido
- **Otimização de Memória e Disco**: Refatoração do `AdvancedDownloader` para usar escritas em stream com `BufWriter`, reduzindo drasticamente o uso de RAM e evitando problemas de 100% de tempo ativo do disco.
- **Confirmação de Verificação**: Corrigido bug onde a verificação de integridade rodava automaticamente no modo avançado; agora o programa solicita confirmação do usuário corretamente.
- **UI/UX**: Limpeza na saída do terminal durante downloads paralelos para uma experiência de barra de progresso mais fluida.
- Corrigido erro do compilador Rust `E0382` em relação à posse (ownership) do tipo `Mime` em `download.rs`.
- Melhorada a segurança de escrita de chunks paralelos para arquivos binários pesados.

## [1.5.1] - 2025-12-18

### Adicionado
- Feature opcional `gui` no Cargo para tornar as dependências da interface gráfica opcionais; compile com `--features gui` para habilitar o suporte a GUI.
- Funções de conveniência de alto nível: `kget::download(...)` e `kget::advanced_download(...)` para facilitar o uso como biblioteca.
- `create_progress_bar_factory(...)` exportado para permitir que consumidores criem barras de progresso `indicatif`.
- Exemplo `examples/lib_usage.rs` demonstrando o uso da biblioteca.
- Instruções de desenvolvimento Docker e integração `docker-compose` para simplificar a compilação, testes e contribuições.

### Alterado
- Atualizado README e `LIB.md` com instruções de uso da biblioteca e exemplos.
- `CONTRIBUTING.md` e traduções atualizadas com o fluxo de trabalho para contribuidores via Docker.
- Divisão do código GUI: adicionado o módulo `gui_types` para que builds CLI funcionem sem a feature de GUI.

### Corrigido / Diversos
- Pequenas correções na documentação e atualizações de tradução (PT-BR/ES).

## [1.5.0] - 2025-05-26

### Adicionado
- Novo crate público Rust: KGet agora pode ser usado como uma biblioteca em seus próprios projetos Rust clique [aqui](LIB.pt-br.md) para saber mais.
- Interface gráfica melhorada: fontes maiores, layout melhor e controles mais intuitivos.
- Integração com a área de transferência para fácil colagem de URLs.
- Botões de download e cancelamento agora sempre visíveis e funcionais na interface gráfica.
- **Modo interativo:** Execute `kget --interactive` para uma experiência tipo REPL com comandos como `download <url> [output]`, `help` e `exit`.

### Alterado
- Projeto renomeado de "KelpsGet" para "KGet" para simplicidade e consistência.
- Esquema de versionamento atualizado de 0.1.4 para 1.5.0 para permitir atualizações menores mais frequentes e rastreamento de versões mais claro.
- Lista de recursos movida do README para o CHANGELOG para manutenção mais fácil e manter o README conciso.

### Removido
- Seção de recursos redundantes ou excessivamente detalhados do README (agora veja o CHANGELOG para todos os recursos).

## [0.1.4] - 2025-05-22

### Adicionado
- Interface Gráfica do Usuário (GUI) para downloads mais fáceis.
- Suporte a download FTP.
- Suporte a download SFTP (autenticação por senha e chave).
- Suporte a download de torrent via links magnet (integra com o daemon Transmission).
- Instruções detalhadas para configuração do daemon Transmission no README.

### Alterado
- Refinado determinação do caminho de saída para alinhar comportamento com `wget`.
- Garantido que `final_path` seja sempre absoluto para evitar erros "Arquivo ou diretório não encontrado" no CWD.
- Atualizado README em inglês, português e espanhol para refletir todos os novos recursos e instruções de configuração.

### Corrigido
- Resolvido erro "Arquivo ou diretório não encontrado" ao baixar sem `-O` garantindo caminhos absolutos.
- Corrigido `validate_filename` para verificar apenas o nome base do arquivo, não o caminho completo.
- Resolvido problemas potenciais com `map_err` em `main.rs` para downloads de torrent e HTTP.

## [0.1.3] - 2025-03-11

### Adicionado
- Modo de download avançado com chunks paralelos e capacidade de retomada
- Suporte automático a compressão (gzip, brotli, lz4)
- Sistema de cache inteligente para downloads repetidos mais rápidos
- Limitação de velocidade e controle de conexão
- Suporte a documentação em múltiplos idiomas

### Alterado
- Melhorado tratamento de erros e feedback do usuário
- Aprimorada barra de progresso com informações mais detalhadas
- Otimizado uso de memória para downloads de arquivos grandes
- Atualizado sistema de configuração de proxy

### Corrigido
- Corrigido problemas de autenticação de proxy
- Resolvido problemas de criação de diretório de cache
- Corrigido tratamento de nível de compressão
- Corrigido tratamento de caminho de arquivo no Windows

### Segurança
- Adicionado tratamento seguro de conexão proxy
- Melhorada validação de URL
- Aprimorado sanitização de nome de arquivo
- Adicionado verificação de espaço antes dos downloads

## [0.1.2] - 2025-03-10

### Adicionado
- Suporte a proxy (HTTP, HTTPS, SOCKS5)
- Autenticação de proxy
- Nomeação personalizada de arquivo de saída
- Detecção de tipo MIME

### Alterado
- Melhorado cálculo de velocidade de download
- Aprimorado exibição da barra de progresso
- Melhores mensagens de erro
- Documentação atualizada

### Corrigido
- Corrigido problemas de timeout de conexão
- Resolvido problemas de permissão de arquivo
- Corrigido análise de URL
- Corrigido exibição da barra de progresso no Windows

## [0.1.1] - 2025-03-09

### Adicionado
- Modo silencioso para integração com scripts
- Barra de progresso básica
- Exibição do tamanho do arquivo
- Rastreamento de velocidade de download

### Alterado
- Melhorado tratamento de erros
- Aprimorada interface de linha de comando
- Melhor manipulação de arquivos
- Instruções de instalação atualizadas

### Corrigido
- Corrigido problemas de manipulação de caminho
- Resolvido problemas de permissão
- Corrigido exibição de progresso
- Corrigido comportamento de sobrescrita de arquivo

## [0.1.0] - 2025-03-08

### Adicionado
- Lançamento inicial
- Funcionalidade básica de download de arquivo
- Interface de linha de comando
- Tratamento básico de erros
- Suporte multiplataforma
