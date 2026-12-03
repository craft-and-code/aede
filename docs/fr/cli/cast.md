# Lire une sélection sur un appareil réseau

```sh
aede cast /chemin/vers/album --protocol slimproto --bind 192.168.1.10 --device 192.168.1.20 --device-volume 20
aede cast /chemin/vers/album --protocol upnp --bind 192.168.1.10 --device http://192.168.1.20:49152/device.xml
aede cast /chemin/vers/album --protocol openhome --bind 192.168.1.10 --device http://192.168.1.20:49152/device.xml
aede cast /chemin/vers/album --protocol googlecast --bind 192.168.1.10 --device 192.168.1.20 --device-certificate EMPREINTE_SHA256_VERIFIEE
```

`--protocol`, `--bind` et `--device` sont obligatoires. SlimProto attend l’IP du lecteur ; UPnP/OpenHome son URL de description, disponible avec [`devices`](devices.md). Le lecteur SlimProto se connecte à Aède, normalement au port TCP 3483 ; `--port N` le change. `--device-volume 0..100` règle explicitement son gain numérique linéaire. Par défaut, le gain du lecteur est conservé, et un nouveau processus Squeezelite peut être muet. Les autres protocoles refusent ces options. `--replace` autorise le remplacement d’une file OpenHome ou d’une session Cast active ; UPnP/SlimProto le refusent.

Google Cast accepte l’IPv4 exacte du récepteur, avec son port de contrôle facultatif (8009 par défaut), et exige `--device-certificate SHA256`. Observer le certificat avec [`devices --protocol googlecast --device IP`](devices.md), identifier indépendamment le récepteur sur un réseau de confiance, puis fournir ses 64 chiffres hexadécimaux SHA-256 sans deux-points. `EMPREINTE_SHA256_VERIFIEE` est un emplacement à remplacer. La découverte/inspection n’établit aucune confiance ; un certificat différent bloque la lecture. Ce profil expérimental conserve le volume du récepteur et refuse les formats incompatibles sans transcodage. Voir le [profil Cast et ses limites](../server/devices.md#google-cast).

Fichier, dossier, M3U/M3U8, collection ou artiste/album/piste catalogué sélectionne 1 à 64 occurrences ordonnées, avec les doublons volontaires. Sans `--dsp-profile FICHIER`, Aède transmet directement les originaux : aucun DSP, WAV temporaire, changement de fréquence ou réduction de précision. `--original` rend ce choix explicite et refuse un profil DSP simultané. La connexion et le tampon du récepteur prennent toujours du temps.

`--dsp-profile FICHIER` applique la session float64 commune et prépare les WAV avant le démarrage du récepteur. La fréquence source est conservée sauf conversion demandée ; les positions multicanales connues sont retenues. Le rendu utilise PCM24 jusqu’à 24 bits entiers, PCM32 pour une source entière 32 bits et float64 pour une source PCM flottante. Une incompatibilité du récepteur provoque un refus, sans réduction implicite de précision ou du nombre de canaux. Les tailles HTTP/RIFF incluent l’alignement, distinct des trames audio. Limites : 1 Gio par WAV, 4 Gio par sélection, avec mémoire bornée par blocs et nettoyage à la fin normale, à l’annulation ou à l’échec.

Répétition/aléatoire/déplacement et historique inféré restent absents. Garder Aède actif ; Ctrl-C demande Stop et ferme la session temporaire. Consulter le [guide des appareils](../server/devices.md) pour les limites et les essais matériels.
