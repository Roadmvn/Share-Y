![ShareY — Capturez. Collez. Les deux modes de capture et leurs raccourcis modifiables](sharey-fr.png)

[English](../README.md) · [Toutes les versions](https://github.com/Roadmvn/Share-Y/releases)

**Sélectionnez une zone, relâchez la souris et collez l’image avec Ctrl + V.** ShareY copie la capture directement dans le presse-papiers. Il ne crée pas de fichier image, même temporaire, et ne transmet pas la capture sur Internet.

## Télécharger

| Système | Fichier | Démarrage |
| --- | --- | --- |
| Windows 10 ou 11 · x64 | [**ShareY.exe**](https://github.com/Roadmvn/Share-Y/releases/latest/download/ShareY.exe) | Double-cliquez sur l’exécutable portable. |
| Linux · x86-64 | [**Archive Linux**](https://github.com/Roadmvn/Share-Y/releases/latest/download/ShareY-linux-x86_64.tar.gz) | Extrayez l’archive et lancez `./sharey`. |

L’exécutable Windows est non signé. Les [empreintes SHA-256](https://github.com/Roadmvn/Share-Y/releases/latest/download/SHA256SUMS.txt) permettent de vérifier les fichiers téléchargés.

### Changer de langue

ShareY s’ouvre en français sur un ordinateur configuré en français et en anglais dans les autres cas. Cliquez sur la roue dentée, puis choisissez **Automatique**, **English** ou **Français** dans **Paramètres → Langue**. Le changement est immédiat et le choix reste mémorisé au redémarrage. Pour suivre à nouveau la langue de l’ordinateur, choisissez **Automatique**.

## Raccourcis

| Action | Raccourci par défaut |
| --- | --- |
| Capturer une zone | **Ctrl + Alt + R** |
| Capturer un écran | **Ctrl + Alt + P** |
| Annuler une sélection | **Échap** ou clic droit |
| Coller l’image | **Ctrl + V** |

Pour changer les touches, cliquez sur le crayon à côté du raccourci et appuyez sur la nouvelle combinaison. Si elle est indisponible, l’ancien raccourci reste actif. Appuyez sur **Échap** pour annuler la modification.

La croix masque la fenêtre. Rouvrez-la depuis l’icône de notification ou en relançant ShareY. Pour quitter, appuyez sur **Maj + Échap** dans la fenêtre ou choisissez **Quitter** dans le menu de l’icône. L’option `--tray` démarre ShareY en arrière-plan.

## Compatibilité et confidentialité

- Sous **Windows et X11**, le plein écran copie le moniteur sous le pointeur. Une sélection peut traverser plusieurs écrans. La version Linux précompilée cible Ubuntu 24.04 ou un système compatible.
- Sous **Wayland**, il faut `grim`, `slurp`, `timeout` et un compositeur compatible avec les protocoles screencopy et wlr data-control. Les raccourcis fonctionnent dans la fenêtre. Le plein écran inclut tous les écrans. Certains bureaux ne proposent pas de zone de notification.
- ShareY conserve les raccourcis dans `ShareY/shortcuts.txt` et la langue dans `ShareY/language.txt` sous le dossier de configuration de l’utilisateur.
- L’image reste accessible aux applications qui lisent le presse-papiers. ShareY demande son exclusion de l’historique et de la synchronisation Windows, et ajoute une indication de confidentialité sous Linux. Un gestionnaire tiers peut garder sa propre copie.

[Compiler et tester le projet](../README.md#build-and-test) · [Licence MIT](../LICENSE)

<a href="https://slint.dev"><img alt="Réalisé avec Slint" src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" width="140"></a>
