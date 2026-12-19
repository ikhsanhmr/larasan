; Hook uninstaller Larasan.
;
; Uninstaller bawaan Tauri menghapus folder pemasangan. Proyek pengguna dan
; data sengaja disimpan di luar folder itu (%APPDATA%\Larasan dan
; Documents\Larasan\www), jadi hook ini TIDAK menghapus apa pun: ia hanya
; memberi tahu pengguna di mana pekerjaannya berada.
!macro NSIS_HOOK_PREUNINSTALL
  ; /SD IDOK wajib: tanpa itu "setup.exe /S" menunggu klik yang tidak akan
  ; datang, dan pencopotan senyap menggantung.
  MessageBox MB_OK "Larasan keeps your work:$\r$\n$\r$\nProjects: $PROFILE\Documents\Larasan\www$\r$\nSettings, data and certificates: $APPDATA\Larasan$\r$\nVhost backups: $APPDATA\Larasan\vhost-backup$\r$\n$\r$\nThe uninstaller removes the Larasan program files and the downloaded servers in $INSTDIR\bin. It leaves your projects, your settings and the vhost backups in place." /SD IDOK
!macroend

; Hook sesudah pencopotan: kunci registry dan sisa berkas program.
;
; P2: kunci HKCU\Software\<penerbit>\<produk> berisi InstallLocation, dan
; nilai "Installer Language" hanya dihapus kalau kotak "Delete app data"
; dicentang, padahal kotak itu bawaan tidak tercentang. Akibatnya pencopotan
; biasa meninggalkan kunci yang menunjuk folder yang sudah tidak ada. Keduanya
; dihapus di sini, di luar kotak centang, dan tidak saat pembaruan.
;
; P1: folder pemasangan tertinggal berisi bin/ (Apache, PHP, MariaDB) dan
; etc/ (vhost dan konfigurasi server yang dibuat Larasan). Keduanya berkas
; program, bukan data pengguna: proyek ada di Documents\Larasan\www dan
; pengaturan ada di %APPDATA%\Larasan, dan keduanya tidak disentuh di sini.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"

    ; Penjaga: tidak pernah menghapus folder yang bisa menunjuk data pengguna.
    ; Kalau $INSTDIR kosong atau sama dengan salah satu folder pengguna, tidak
    ; ada satu berkas pun yang dihapus, dan sebabnya dicatat di log pencopotan.
    ; Jumlah pemisah jalur di $INSTDIR. Jalur pemasangan yang wajar punya
    ; sekurangnya tiga ("C:\Users\x\AppData\Local\Larasan"); akar drive
    ; dan folder tingkat satu tidak. Dihitung tanpa StrFunc supaya tidak
    ; bergantung pada include yang bisa berubah.
    StrCpy $R0 0
    StrCpy $R1 0
    StrLen $R2 $INSTDIR
    penjaga_hitung_pemisah:
      ${If} $R1 >= $R2
        Goto penjaga_selesai
      ${EndIf}
      StrCpy $R3 $INSTDIR 1 $R1
      ${If} $R3 == "\"
        IntOp $R0 $R0 + 1
      ${EndIf}
      IntOp $R1 $R1 + 1
      Goto penjaga_hitung_pemisah
    penjaga_selesai:

    ${If} $INSTDIR == ""
    ${OrIf} $INSTDIR == "$APPDATA"
    ${OrIf} $INSTDIR == "$PROFILE"
    ${OrIf} $INSTDIR == "$PROFILE\Documents"
    ${OrIf} $INSTDIR == "$LOCALAPPDATA"
    ${OrIf} "${PRODUCTNAME}" == ""
    ${OrIf} $R0 < 3
      DetailPrint "Larasan: $INSTDIR is not a Larasan install folder, so no files were removed."
    ${Else}
      ; Seluruh folder pemasangan, bukan hanya berkas versi ini: pemasangan di
      ; atas versi lama meninggalkan berkas versi lama yang tidak dikenal
      ; uninstaller baru, dan folder pemasangannya tetap ada sesudah copot.
      ; Data pengguna ada di luar folder ini (Documents\Larasan dan
      ; %APPDATA%\Larasan), jadi tidak ada yang hilang.
      RMDir /r "$INSTDIR"
    ${EndIf}
  ${EndIf}
!macroend
