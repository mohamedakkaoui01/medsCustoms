!ifndef MEDSCUSTOMS_PRIVACY_PAGE_INCLUDED
!define MEDSCUSTOMS_PRIVACY_PAGE_INCLUDED
!include nsDialogs.nsh

Var MedsCustomsPrivacyCheckbox

LangString MedsCustomsPrivacyTitle 1033 "Privacy"
LangString MedsCustomsPrivacyTitle 1034 "Privacidad"
LangString MedsCustomsPrivacyTitle 1036 "Confidentialité"
LangString MedsCustomsPrivacySubtitle 1033 "Optional connections and your preferences"
LangString MedsCustomsPrivacySubtitle 1034 "Conexiones opcionales y tus preferencias"
LangString MedsCustomsPrivacySubtitle 1036 "Connexions facultatives et préférences"
LangString MedsCustomsPrivacyBody 1033 "medsCustoms has no analytics or telemetry. Updates are manual. AI usage reads client credentials locally and authenticates only with its provider.$\r$\n$\r$\nWeather is enabled by default and needs a city or Windows location permission. Approximate coordinates go to Open-Meteo, or MET Norway as a backup; city lookup may use BigDataCloud. Wallpapers are bundled locally. These services see your IP.$\r$\n$\r$\nPreferences and caches stay on your PC. Optional connections can be disabled in Settings. Updates preserve existing choices."
LangString MedsCustomsPrivacyBody 1034 "medsCustoms no tiene analítica ni telemetría. Las actualizaciones son manuales. El uso de IA lee credenciales locales y se autentica solo con su proveedor.$\r$\n$\r$\nEl clima está activo por defecto y necesita una ciudad o permiso de ubicación de Windows. Envía coordenadas aproximadas a Open-Meteo, o MET Norway como respaldo; buscar la ciudad puede usar BigDataCloud. Los fondos estan incluidos localmente. Estos servicios reciben tu IP.$\r$\n$\r$\nAjustes y cachés quedan en tu PC. Puedes desactivar estas conexiones en Ajustes. Las actualizaciones conservan tus preferencias."
LangString MedsCustomsPrivacyBody 1036 "medsCustoms n'a ni analyse ni télémétrie. Les mises à jour sont manuelles. L'usage IA lit les identifiants locaux et s'authentifie uniquement auprès du fournisseur concerné.$\r$\n$\r$\nLa météo est activée par défaut et nécessite une ville ou l'autorisation de localisation Windows. Les coordonnées approximatives vont à Open-Meteo, ou MET Norway en secours ; la ville peut être recherchée via BigDataCloud. Les fonds sont inclus localement. Ces services voient votre IP.$\r$\n$\r$\nRéglages et caches restent sur votre PC. Ces connexions se désactivent dans Paramètres. Les choix existants sont conservés."
LangString MedsCustomsPrivacyOfflineLabel 1033 "Disable update checks, AI usage and weather on first launch"
LangString MedsCustomsPrivacyOfflineLabel 1034 "Desactivar consultas de actualizaciones, uso de IA y clima al iniciar"
LangString MedsCustomsPrivacyOfflineLabel 1036 "Désactiver les recherches de mises à jour, l'usage IA et la météo au démarrage"
LangString MedsCustomsPrivacyExisting 1033 "An existing configuration was found. Change these choices in Settings."
LangString MedsCustomsPrivacyExisting 1034 "Ya existe una configuración. Cambia estas opciones desde Ajustes."
LangString MedsCustomsPrivacyExisting 1036 "Une configuration existe déjà. Modifiez ces choix dans Paramètres."

Function MedsCustomsPrivacyPage
  IfSilent 0 +2
    Abort
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(MedsCustomsPrivacyTitle)" "$(MedsCustomsPrivacySubtitle)"
  nsDialogs::Create 1018
  Pop $R0
  ${If} $R0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 58% "$(MedsCustomsPrivacyBody)"
  Pop $R0
  ${NSD_CreateCheckbox} 0 74% 100% 12% "$(MedsCustomsPrivacyOfflineLabel)"
  Pop $MedsCustomsPrivacyCheckbox
  ${If} ${FileExists} "$APPDATA\medsCustoms\config.json"
    EnableWindow $MedsCustomsPrivacyCheckbox 0
    ${NSD_CreateLabel} 0 87% 100% 12% "$(MedsCustomsPrivacyExisting)"
    Pop $R0
  ${ElseIf} $MedsCustomsPrivacyOffline = 1
    ${NSD_SetState} $MedsCustomsPrivacyCheckbox ${BST_CHECKED}
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function MedsCustomsPrivacyLeave
  ${NSD_GetState} $MedsCustomsPrivacyCheckbox $MedsCustomsPrivacyOffline
FunctionEnd

!endif
