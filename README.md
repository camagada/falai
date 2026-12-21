# Falai

**Aplicativo gratuito, de código aberto e 100% offline para transcrição de voz para texto.**

O Falai é um aplicativo desktop multiplataforma focado em privacidade e simplicidade. Pressione um atalho, fale, e o texto aparece automaticamente no campo onde o cursor estiver — tudo processado localmente no seu computador, sem enviar áudio para a nuvem.

## Por que usar o Falai?

- **Gratuito e aberto:** código aberto sob licença MIT para usar, adaptar e melhorar.
- **Privado:** sua voz nunca sai da sua máquina; toda a transcrição roda localmente.
- **Rápido e simples:** aperte um atalho, fale e receba o texto pronto no aplicativo em foco.
- **Personalizável:** tema azul, sobreposição de gravação com mascote animado que reage à sua voz e suporte a vários modelos locais.

## Como funciona

1. **Pressione** o atalho configurado (segure para gravar e solte para parar, ou dê um toque para ligar/desligar a gravação).
2. **Fale** enquanto a sobreposição de gravação estiver ativa.
3. **Solte** o atalho e o Falai processa o áudio localmente.
4. **Receba** o texto transcrito colado diretamente no aplicativo em que você está trabalhando.

Todo o fluxo acontece no seu computador:

- Detecção de silêncio e voz (VAD) com **Silero VAD**
- Transcrição com modelos à sua escolha:
  - **Whisper** (Small / Medium / Turbo / Large), com aceleração por GPU quando disponível
  - **Parakeet V3**, otimizado para CPU com detecção automática de idioma
- Compatível com **Linux**, **macOS** e **Windows**

## Início rápido

Para instruções de compilação e dependências por sistema operacional, consulte [BUILD.md](BUILD.md).

### Modo Debug

O Falai possui um modo de depuração acessível pelo atalho:

- **macOS:** `Cmd+Shift+D`
- **Windows / Linux:** `Ctrl+Shift+D`

### Parâmetros de linha de comando (CLI)

O Falai aceita flags de linha de comando para controlar uma instância em execução ou personalizar a inicialização :

**Controle remoto** (envia o comando para a instância já aberta; se o Falai não estiver rodando, as flags de alternância iniciam o app e começam a gravar):

```bash
falai --toggle-transcription    # Liga/desliga a gravação
falai --toggle-post-process     # Liga/desliga a gravação com pós-processamento
falai --cancel                  # Cancela a operação atual
```

**Opções de inicialização:**

```bash
falai --start-hidden            # Inicia oculto na bandeja (sem abrir a janela)
falai --no-tray                 # Inicia sem ícone na bandeja do sistema
falai --debug                   # Ativa logs detalhados de depuração
falai --help                    # Mostra todas as flags disponíveis
```

As flags podem ser combinadas para cenários de inicialização automática:

```bash
falai --start-hidden --no-tray
```

Sem ícone na bandeja, fechar a janela encerra o Falai no Windows e no Linux (no macOS ele permanece no Dock).

> **Dica no macOS:** quando instalado como app bundle, execute o binário diretamente:
>
> ```bash
> /Applications/Falai.app/Contents/MacOS/falai --toggle-transcription
> ```

### Hook de transcrição

Usuários avançados no macOS e Linux podem transformar o texto logo antes de o Falai colar. Crie um executável em `hooks/transcription` dentro da pasta de dados do aplicativo (`~/Library/Application Support/com.pais.handy/` no macOS ou `~/.local/share/com.pais.handy/` no Linux). O Falai envia o texto via `stdin` (após qualquer pós-processamento por LLM) e cola o que vier em `stdout`. Se o hook falhar ou demorar mais de 30 segundos, o texto original é colado.

O hook não herda o `PATH` completo do seu shell, então prefira caminhos absolutos para binários externos.

## Notas para Linux

### Ícone na bandeja no GNOME

No GNOME puro, ícones de bandeja não aparecem por padrão. Para exibir o ícone do Falai na barra superior e usar o modo **Iniciar oculto**:

```bash
sudo apt install gnome-shell-extension-appindicator
```

Reinicie a sessão (logout/login) e ative a extensão:

```bash
gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com
```

### Sobreposição de gravação (Overlay)

Por padrão, o Falai usa a sobreposição **Minimalista** (que exibe o mascote animado reagindo ao volume da sua voz). Você pode alternar entre **Nenhum**, **Minimalista** e **Ao vivo** em **Configurações → Avançado → Sobreposição**.

Se algum compositor no Linux roubar o foco durante a colagem quando a sobreposição estiver visível, defina a Sobreposição como **Nenhum** e ative o **Retorno Sonoro (Audio Feedback)**.

### Método de colagem e ferramentas de entrada

No Linux, o padrão é colar com **Shift+Insert** (**Área de Transferência (Shift+Insert)** em **Avançado → Método de Colar**), funcionando tanto em apps gráficos quanto em terminais.

Para que a colagem/digitação funcione corretamente, instale a ferramenta recomendada para o seu servidor gráfico:

| Servidor gráfico | Ferramenta | Comando de instalação                            |
| ---------------- | ---------- | ------------------------------------------------ |
| X11              | `xdotool`  | `sudo apt install xdotool`                       |
| Wayland          | `wtype`    | `sudo apt install wtype`                         |
| Ambos            | `dotool`   | `sudo apt install dotool` (requer grupo `input`) |

Para usar `dotool`, adicione seu usuário ao grupo `input` e refaça o login:

```bash
sudo usermod -aG input $USER
```

### Atalhos globais no Wayland

No Wayland, atalhos globais devem ser configurados no próprio ambiente gráfico apontando para as flags de CLI:

- **GNOME:** _Configurações → Teclado → Atalhos de teclado → Atalhos personalizados_ → Comando: `falai --toggle-transcription`
- **KDE Plasma:** _Configurações do Sistema → Atalhos → Atalhos personalizados_ → Comando: `falai --toggle-transcription`
- **Sway / i3:**
  ```ini
  bindsym $mod+o exec falai --toggle-transcription
  ```
- **Hyprland:**
  ```ini
  bind = $mainMod, O, exec, falai --toggle-transcription
  ```

Também é possível acionar via sinal Unix: `pkill -USR2 -n falai` (alterna transcrição sem encerrar o processo).

### Dependência `libgtk-layer-shell`

Se a inicialização falhar por falta de `libgtk-layer-shell.so.0`, instale o pacote correspondente à sua distribuição:

| Distro          | Pacote                | Comando                                |
| --------------- | --------------------- | -------------------------------------- |
| Ubuntu / Debian | `libgtk-layer-shell0` | `sudo apt install libgtk-layer-shell0` |
| Fedora / RHEL   | `gtk-layer-shell`     | `sudo dnf install gtk-layer-shell`     |
| Arch Linux      | `gtk-layer-shell`     | `sudo pacman -S gtk-layer-shell`       |

## Notas para macOS e Windows

- **Microfones Bluetooth (macOS):** ao usar o microfone de um fone Bluetooth, o macOS muda para áudio bidirecional e reduz temporariamente a qualidade de reprodução. Para evitar isso, mantenha o fone como saída e selecione o microfone embutido ou externo como entrada.
- **Tecla `fn` / Globo (macOS):** atalhos com a tecla `fn` só funcionam em teclados Apple; teclados de terceiros tratam `Fn` no firmware e não enviam evento ao sistema.
- **Aplicativos como Administrador (Windows):** o Windows bloqueia a colagem em janelas elevadas se o Falai estiver rodando como usuário comum. Quando isso ocorre, a transcrição fica salva no **Histórico**. Para colar nesses apps, execute o Falai como administrador.

## Atualizações e Releases

O Falai verifica e baixa atualizações diretamente das [Releases de camagada/falai](https://github.com/camagada/falai/releases) usando o manifesto `latest.json` assinado com `minisign` (chave pública em [`src-tauri/tauri.conf.json`](src-tauri/tauri.conf.json)).

> No Linux, a atualização automática no aplicativo substitui o binário automaticamente ao usar o **AppImage**. Em instalações via `.deb`, o aplicativo notifica a nova versão e você pode atualizar baixando o novo pacote `.deb`.

Para verificar manualmente a assinatura de um artefato baixado:

```bash
ARTIFACT="Falai_0.10.3_amd64.AppImage"

python3 - "$ARTIFACT" <<'PY'
import base64, pathlib, sys
artifact = sys.argv[1]
pub = pathlib.Path("Falai.pub.b64").read_text().strip()
pathlib.Path("Falai.pub").write_bytes(base64.b64decode(pub))
sig = pathlib.Path(f"{artifact}.sig").read_text().strip()
pathlib.Path(f"{artifact}.minisig").write_bytes(base64.b64decode(sig))
PY

minisign -Vm "$ARTIFACT" -p Falai.pub -x "$ARTIFACT.minisig"
```

## Solução de problemas

### Instalação manual de modelos (redes restritas ou proxy)

Se o download automático de modelos estiver bloqueado:

1. Abra **Configurações → Sobre** no Falai para copiar o **Diretório de Dados do Aplicativo** (ou use os caminhos padrão):
   - **Linux:** `~/.local/share/com.pais.handy/models`
   - **macOS:** `~/Library/Application Support/com.pais.handy/models`
   - **Windows:** `%APPDATA%\com.pais.handy\models`
2. Coloque o arquivo `.bin` (Whisper) ou `.gguf` diretamente na pasta `models` sem renomeá-lo. Modelos já presentes no cache compartilhado do Hugging Face (`~/.cache/huggingface/hub`) também são detectados automaticamente.
3. Reinicie o Falai e selecione o modelo em **Configurações → Modelos**.

### Falhas de renderização ou inicialização no Linux

- **Desabilitar GTK layer shell:**
  ```bash
  HANDY_NO_GTK_LAYER_SHELL=1 falai
  ```
- **Renderizador WebKitGTK:** caso enfrente tela preta ou travamento gráfico, ajuste o renderizador via variável de ambiente:
  ```bash
  WEBKIT_DISABLE_DMABUF_RENDERER=1 falai
  # ou
  WEBKIT_DMABUF_RENDERER_FORCE_SHM=1 falai
  ```
- **Wayland nativo no AppImage:** o AppImage usa X11 por padrão. Para forçar Wayland nativo:
  ```bash
  HANDY_GDK_BACKEND=wayland ./Falai_x.y.z_amd64.AppImage
  ```

### Overlays Vulkan no Windows

Por padrão no Windows, camadas implícitas do Vulkan são ignoradas para evitar conflitos com overlays de jogos e captura. Para reativar (ex.: depuração):

```powershell
$env:HANDY_KEEP_VULKAN_IMPLICIT_LAYERS = "1"
& "$env:ProgramFiles\Falai\Falai.exe"
```

### Problemas?

Abra uma issue em [github.com/camagada/falai/issues](https://github.com/camagada/falai/issues) informando sua versão, sistema operacional e ambiente gráfico.

## Licença

Licença MIT — veja o arquivo [LICENSE](LICENSE) para mais detalhes.

## Agradecimentos

- **Whisper** (OpenAI) pelo modelo de reconhecimento de fala
- **ggml** pela biblioteca de tensores multiplataforma
- **Silero** pelo VAD leve e preciso
- **Tauri** pelo framework desktop em Rust
