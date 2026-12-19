; Hook uninstaller Larasan.
;
; Uninstaller bawaan Tauri menghapus folder pemasangan. Proyek pengguna dan
; data sengaja disimpan di luar folder itu (%APPDATA%\Larasan dan
; Documents\Larasan\www), jadi hook ini TIDAK menghapus apa pun: ia hanya
; memberi tahu pengguna di mana pekerjaannya berada.
!macro NSIS_HOOK_PREUNINSTALL
  ; /SD IDOK wajib: tanpa itu "setup.exe /S" menunggu klik yang tidak akan
  ; datang, dan pencopotan senyap menggantung.
  MessageBox MB_OK "Larasan keeps your work:$\r$\n$\r$\nProjects: $PROFILE\Documents\Larasan\www$\r$\nSettings, data and certificates: $APPDATA\Larasan$\r$\nVhost files and their dated copies: $INSTDIR\etc\vhosts$\r$\n$\r$\nThe uninstaller removes the Larasan program files and the downloaded servers in $INSTDIR\bin. It leaves your projects and settings in place, and it leaves $INSTDIR\etc alone because your own vhost files live there." /SD IDOK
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

    RMDir /r "$INSTDIR\bin"
    ; etc/ SENGAJA tidak dihapus. Salinan bertanggal vhost yang ditulis Larasan
    ; (.bak-<tanggal>) ada DI DALAM folder itu, bukan di folder data, dan vhost
    ; buatan pengguna tidak pernah disalin ke mana pun. Menghapus etc/ berarti
    ; menghapus satu-satunya salinan berkas buatan pengguna.
    RMDir "$INSTDIR"
  ${EndIf}
!macroend
