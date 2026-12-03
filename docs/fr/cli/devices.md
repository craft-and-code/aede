# Découvrir les appareils audio réseau

```sh
aede devices --bind 192.168.1.10
```

Indiquer l’interface IPv4 exacte de cette machine sur le réseau local. La commande effectue une recherche SSDP bornée de lecteurs UPnP AV/OpenHome, puis affiche nom, protocole pris en charge et URL de description. Elle ne scanne pas le catalogue, ne change pas les comptes et ne lance pas de découverte permanente.

Reprendre une URL affichée avec [`cast`](cast.md). Les lecteurs SlimProto se connectent explicitement à Aède et ne figurent donc pas dans cette liste SSDP. Une liste vide peut venir du multicast bloqué, d’une mauvaise interface ou d’un appareil sans service reconnu. Une URL explicite reste utilisable si la découverte est bloquée.

`--protocol googlecast` choisit une découverte mDNS bornée des récepteurs Cast au lieu de SSDP. Ajouter `--device IP[:PORT]` inspecte l’empreinte SHA-256 du certificat TLS d’un récepteur, sans lecture ; le port de contrôle vaut 8009 par défaut. Identifier indépendamment le récepteur avant d’utiliser cette empreinte avec `cast --device-certificate`. L’inspection ne mémorise aucune confiance et n’apparie pas l’appareil.

```sh
aede devices --bind 192.168.1.10 --protocol googlecast
aede devices --bind 192.168.1.10 --protocol googlecast --device 192.168.1.20
```

Ce premier profil utilise IPv4 privée/de lien local/de boucle locale, sans DNS, redirection ni contrôle vers un autre hôte/port. Les descriptions découvertes correspondent à leur émetteur. Le [guide des appareils réseau](../server/devices.md) détaille les limites et essais par la communauté. La compatibilité matérielle reste expérimentale.
