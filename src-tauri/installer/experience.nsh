; Keep installation actions separate from Windows' explicit uninstall entry.
LangString YSBrowse ${LANG_SIMPCHINESE} "点击“浏览”选择文件夹，或直接输入路径。"
LangString YSBrowse ${LANG_ENGLISH} "Browse for a folder or enter a path below."
LangString YSInstall ${LANG_SIMPCHINESE} "安装"
LangString YSUpdate ${LANG_SIMPCHINESE} "立即更新"
LangString YSRepair ${LANG_SIMPCHINESE} "修复安装"
LangString YSIntro ${LANG_SIMPCHINESE} "截图、标注、翻译与录制 GIF。$\r$\n随时从系统托盘打开 YeahShot。"
LangString YSKeep ${LANG_SIMPCHINESE} "在原位置更新，保留设置、历史记录和快捷方式。"
LangString YSRestore ${LANG_SIMPCHINESE} "重新安装程序文件，保留设置和历史记录。"
LangString YSFolder ${LANG_SIMPCHINESE} "安装位置"
LangString YSChange ${LANG_SIMPCHINESE} "更改位置"
LangString YSComplete ${LANG_SIMPCHINESE} "安装完成"
LangString YSUpdated ${LANG_SIMPCHINESE} "更新完成"
LangString YSRepaired ${LANG_SIMPCHINESE} "修复完成"
LangString YSReady ${LANG_SIMPCHINESE} "YeahShot ${VERSION} 已就绪。$\r$\n启动后，可在系统托盘中找到它。"
LangString YSLaunch ${LANG_SIMPCHINESE} "启动 YeahShot"
LangString YSPortable ${LANG_SIMPCHINESE} "此目录包含便携版，请另选安装位置。"
LangString YSBack ${LANG_SIMPCHINESE} "已安装更新的版本 $ExistingVersion。要回退到 ${VERSION} 吗？"
LangString YSInstall ${LANG_ENGLISH} "Install"
LangString YSUpdate ${LANG_ENGLISH} "Update"
LangString YSRepair ${LANG_ENGLISH} "Repair"
LangString YSIntro ${LANG_ENGLISH} "Capture, annotate, translate and record GIFs. Access YeahShot from the system tray."
LangString YSKeep ${LANG_ENGLISH} "Update in place and keep your settings, history and shortcuts."
LangString YSRestore ${LANG_ENGLISH} "Restore the application files and keep your settings and history."
LangString YSFolder ${LANG_ENGLISH} "Install location"
LangString YSChange ${LANG_ENGLISH} "Change location"
LangString YSComplete ${LANG_ENGLISH} "Installation complete"
LangString YSUpdated ${LANG_ENGLISH} "Update complete"
LangString YSRepaired ${LANG_ENGLISH} "Repair complete"
LangString YSReady ${LANG_ENGLISH} "YeahShot ${VERSION} is ready. Once launched, you can find it in the system tray."
LangString YSLaunch ${LANG_ENGLISH} "Launch YeahShot"
LangString YSPortable ${LANG_ENGLISH} "This folder contains a portable copy. Choose another folder."
LangString YSBack ${LANG_ENGLISH} "A newer version ($ExistingVersion) is installed. Go back to ${VERSION}?"

Function PrepareExperience
  StrCpy $ActionText "$(YSInstall)"
  StrCpy $DoneText "$(YSComplete)"
  StrCpy $IntroText "$(YSIntro)"
  StrCpy $VersionText "v${VERSION}"
  ReadRegStr $ExistingVersion SHCTX "${UNINSTKEY}" "DisplayVersion"
  ReadRegStr $PreviousInstallDir SHCTX "${MANUPRODUCTKEY}" ""
  ${If} $PreviousInstallDir == ""
    ReadRegStr $PreviousInstallDir SHCTX "${UNINSTKEY}" "InstallLocation"
    ${If} $PreviousInstallDir != ""
      nsis_tauri_utils::StrReplace "$PreviousInstallDir" '$\"' ""
      Pop $PreviousInstallDir
    ${EndIf}
  ${EndIf}
  ${If} $PreviousInstallDir == ""
    Return
  ${EndIf}
  ${If} $ExistingVersion == ""
  ${AndIfNot} ${FileExists} "$PreviousInstallDir\${MAINBINARYNAME}.exe"
    Return
  ${EndIf}
  ${If} $CmdLineInstallDir != ""
  ${AndIf} $CmdLineInstallDir != $PreviousInstallDir
    Return
  ${EndIf}
  ${If} ${FileExists} "$PreviousInstallDir\portable.flag"
    Return
  ${EndIf}
  StrCpy $INSTDIR $PreviousInstallDir
  StrCpy $InPlace 1
  StrCpy $UpdateMode 1
  StrCpy $ActionText "$(YSUpdate)"
  StrCpy $DoneText "$(YSUpdated)"
  StrCpy $IntroText "$(YSKeep)"
  ${If} $ExistingVersion != ""
    nsis_tauri_utils::SemverCompare "${VERSION}" $ExistingVersion
    Pop $VersionCompareResult
    StrCpy $VersionText "v$ExistingVersion    →    v${VERSION}"
    ${If} $VersionCompareResult == 0
      StrCpy $ActionText "$(YSRepair)"
      StrCpy $DoneText "$(YSRepaired)"
      StrCpy $IntroText "$(YSRestore)"
      StrCpy $VersionText "v${VERSION}"
    ${ElseIf} $VersionCompareResult == -1
      ${If} ${Silent}
      ${OrIf} $PassiveMode = 1
        Abort
      ${EndIf}
      MessageBox MB_ICONEXCLAMATION|MB_YESNO|MB_DEFBUTTON2 "$(YSBack)" IDYES +2
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

Function LegacyMigration
  ; Never invoke the previous NSIS uninstaller, even for passive upgrades.
  ${If} $InPlace = 1
    Abort
  ${EndIf}
  Call FindWixInstall
  ${If} $WixSearchResult == ""
    Abort
  ${EndIf}
  Call PageReinstall
FunctionEnd

Function DirectoryOnlyOnRequest
  ${If} $PassiveMode = 1
  ${OrIf} $InPlace = 1
  ${OrIf} $ChooseFolder != 1
    Abort
  ${EndIf}
FunctionEnd

Function ShowDirectory
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$ActionText"
FunctionEnd

Function ChangeFolder
  Pop $0
  StrCpy $ChooseFolder 1
  System::Call 'user32::PostMessageW(p $HWNDPARENT, i 0x408, p 1, p 0)'
FunctionEnd

Var TitleFont
Var BodyFont
Function ApplyFonts
  ${If} $TitleFont == ""
    CreateFont $TitleFont "Microsoft YaHei UI" 13 700
    CreateFont $BodyFont "Microsoft YaHei UI" 9 400
    CreateFont $CaptionFont "Segoe UI" 10 600
  ${EndIf}
FunctionEnd

Function ShowStart
  StrCpy $ChooseFolder 0
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$ActionText"
  Call ApplyFonts
  SendMessage $mui.WelcomePage.Title ${WM_SETFONT} $TitleFont 1
  ShowWindow $mui.WelcomePage.Text ${SW_HIDE}
  ${NSD_SetText} $mui.WelcomePage.Title "$ActionText YeahShot"
  ${NSD_CreateLabel} 120u 37u 190u 14u "$VersionText"
  Pop $0
  SendMessage $0 ${WM_SETFONT} $CaptionFont 1
  SetCtlColors $0 "006BA8" "FFFFFF"
  ${NSD_CreateLabel} 120u 64u 184u 35u "$IntroText"
  Pop $0
  SendMessage $0 ${WM_SETFONT} $BodyFont 1
  SetCtlColors $0 "364B65" "FFFFFF"
  ${NSD_CreateLabel} 120u 113u 105u 13u "$(YSFolder)"
  Pop $0
  SendMessage $0 ${WM_SETFONT} $BodyFont 1
  SetCtlColors $0 "52677E" "FFFFFF"
  ${NSD_CreateLabel} 120u 131u 185u 55u "$INSTDIR"
  Pop $PathLabel
  ${NSD_AddStyle} $PathLabel "${SS_EDITCONTROL}|${SS_NOPREFIX}"
  SendMessage $PathLabel ${WM_SETFONT} $BodyFont 1
  SetCtlColors $PathLabel "183452" "FFFFFF"
  ${If} $InPlace != 1
    ${NSD_CreateLink} 230u 113u 78u 13u "$(YSChange)"
    Pop $ChangeLink
    SendMessage $ChangeLink ${WM_SETFONT} $BodyFont 1
    SetCtlColors $ChangeLink "006BA8" "FFFFFF"
    ${NSD_OnClick} $ChangeLink ChangeFolder
  ${EndIf}
FunctionEnd

Function ShowDone
  Call ApplyFonts
  SendMessage $mui.FinishPage.Title ${WM_SETFONT} $TitleFont 1
  SendMessage $mui.FinishPage.Text ${WM_SETFONT} $BodyFont 1
  SendMessage $mui.FinishPage.Run ${WM_SETFONT} $BodyFont 1
  SendMessage $mui.FinishPage.ShowReadme ${WM_SETFONT} $BodyFont 1
  ${If} $InPlace = 1
  ${OrIf} $NoShortcutMode = 1
    ${NSD_Uncheck} $mui.FinishPage.ShowReadme
    ShowWindow $mui.FinishPage.ShowReadme ${SW_HIDE}
    ${NSD_SetFocus} $mui.FinishPage.Run
  ${EndIf}
FunctionEnd
