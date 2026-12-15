## Added

### en
- **Tray icon for the desktop app on Linux and Windows:** its menu shows how many downloads are active and offers
  Open KGet, Pause All and Quit KGet; a left click opens the window. Paused downloads show a Resume button that
  continues from the partial file.
- Closing the window keeps KGet running in the tray, and downloads continue. On Linux this needs a tray host
  (KDE, Xfce, Cinnamon, MATE and Ubuntu's GNOME have one); on GNOME without the AppIndicator extension, closing the
  window quits KGet as before. The Linux tray needs no GTK or libappindicator. macOS is unchanged.
- **Notifications** when a download finishes or fails, also while the window is closed.
- **One app per user:** opening KGet again (menu, desktop file, a link) shows the running app's window instead of
  starting a second one, and passes along the URL it was opened with.

### pt-BR
- **Ícone na bandeja para o app de desktop no Linux e no Windows:** o menu mostra quantos downloads estão ativos e
  oferece Open KGet, Pause All e Quit KGet; um clique com o botão esquerdo abre a janela. Downloads pausados mostram
  um botão Resume que continua do arquivo parcial.
- Fechar a janela deixa o KGet rodando na bandeja, e os downloads continuam. No Linux isso precisa de um host de
  bandeja (KDE, Xfce, Cinnamon, MATE e o GNOME do Ubuntu têm um); no GNOME sem a extensão AppIndicator, fechar a
  janela encerra o KGet como antes. A bandeja do Linux não precisa de GTK nem de libappindicator. O macOS não muda.
- **Notificações** quando um download termina ou falha, também com a janela fechada.
- **Um app só por usuário:** abrir o KGet de novo (menu, arquivo .desktop, um link) mostra a janela do app que já está
  aberto em vez de iniciar outro, e repassa a URL com que foi aberto.

### es
- **Icono en la bandeja para la app de escritorio en Linux y Windows:** su menú muestra cuántas descargas están
  activas y ofrece Open KGet, Pause All y Quit KGet; un clic izquierdo abre la ventana. Las descargas en pausa muestran
  un botón Resume que continúa desde el archivo parcial.
- Cerrar la ventana deja KGet funcionando en la bandeja, y las descargas siguen. En Linux esto necesita un host de
  bandeja (KDE, Xfce, Cinnamon, MATE y el GNOME de Ubuntu lo tienen); en GNOME sin la extensión AppIndicator, cerrar la
  ventana cierra KGet como antes. La bandeja de Linux no necesita GTK ni libappindicator. macOS no cambia.
- **Notificaciones** cuando una descarga termina o falla, también con la ventana cerrada.
- **Una sola app por usuario:** abrir KGet otra vez (menú, archivo .desktop, un enlace) muestra la ventana de la app
  que ya está abierta en lugar de iniciar otra, y le pasa la URL con la que se abrió.

## Developer

### en
- CI runs the desktop app's unit tests on Linux and Windows.

### pt-BR
- O CI roda os testes unitários do app de desktop no Linux e no Windows.

### es
- El CI ejecuta las pruebas unitarias de la app de escritorio en Linux y Windows.
