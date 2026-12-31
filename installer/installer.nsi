; Gerar (depois de cargo build --release):
;   makensis /INPUTCHARSET UTF8 /DVERSION=0.2.0 installer\installer.nsi
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!define APP "Axios Temp"
!define EXE "axios-temp.exe"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"

Name "${APP}"
OutFile "..\dist\AxiosTemp-${VERSION}-setup.exe"
; Program Files: o app abre como administrador, então o .exe não pode ficar
; numa pasta que qualquer programa consegue sobrescrever.
InstallDir "$PROGRAMFILES64\${APP}"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=${LANG_PORTUGUESEBR} "ProductName" "${APP}"
VIAddVersionKey /LANG=${LANG_PORTUGUESEBR} "FileDescription" "Instalador do ${APP}"
VIAddVersionKey /LANG=${LANG_PORTUGUESEBR} "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_PORTUGUESEBR} "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_PORTUGUESEBR} "LegalCopyright" ""

Var IsUpdate

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "O ${APP} precisa do Windows de 64 bits."
    Abort
  ${EndIf}
  SetRegView 64
  ; Atualização feita pelo próprio app: silenciosa (/S) e com /UPDATE.
  StrCpy $IsUpdate 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
  ${EndIf}
FunctionEnd

Section "${APP}" SecApp
  SectionIn RO
  SetShellVarContext all
  ; Atualização: fecha o app aberto para poder trocar o .exe.
  nsExec::Exec 'taskkill /F /IM ${EXE}'
  Sleep 500
  SetOutPath "$INSTDIR"
  File "..\target\release\${EXE}"
  File /oname=LICENSE-PawnIO.Modules.txt "..\assets\pawnio\COPYING"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"

  WriteRegStr HKLM "${UNINST}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKLM "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINST}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINST}" "EstimatedSize" $0
SectionEnd

Section "Driver de temperatura da CPU (PawnIO)" SecDriver
  ; Na atualização não: quem removeu o driver não o ganha de volta.
  ${If} $IsUpdate == 0
    DetailPrint "Instalando o driver de temperatura da CPU..."
    ExecWait '"$INSTDIR\${EXE}" --setup-driver' $0
    ${If} $0 == 3010
      SetRebootFlag true
    ${ElseIf} $0 != 0
      MessageBox MB_ICONEXCLAMATION "O driver de temperatura da CPU não foi instalado (código $0). Dá para tentar de novo dentro do app." /SD IDOK
    ${EndIf}
  ${EndIf}
SectionEnd

Section "Atalho na área de trabalho" SecDesktop
  SetShellVarContext all
  ; Quem apagou o atalho não o ganha de volta a cada atualização.
  ${If} $IsUpdate == 0
    CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}"
  ${EndIf}
SectionEnd

Function .onInstSuccess
  ${If} $IsUpdate == 1
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

Section "Uninstall"
  SetShellVarContext all
  nsExec::Exec 'taskkill /F /IM ${EXE}'
  Sleep 500
  ; "Iniciar junto com o Windows": o app cria esta tarefa nos ajustes.
  nsExec::Exec 'schtasks /Delete /TN "${APP}" /F'
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\LICENSE-PawnIO.Modules.txt"
  Delete "$INSTDIR\atualizacao.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegKey HKLM "${UNINST}"
SectionEnd
