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

    ; Penjaga dengan DAFTAR IZIN, bukan daftar larangan.
    ;
    ; Daftar larangan selalu kalah: menolak lima jalur persis tetap meloloskan
    ; C:\Users\bob\Documents\Larasan, C:\Users\bob\Desktop, dan folder
    ; lain yang lebih dalam dari folder pengguna. Folder pemasangan hanya
    ; dihapus kalau DUA syarat ini benar:
    ;   1. $INSTDIR berada di bawah $LOCALAPPDATA atau $PROGRAMFILES, dan
    ;   2. nama folder terakhirnya sama dengan nama produk.
    ; Selain itu tidak ada satu berkas pun yang dihapus, dan pesannya menyebut
    ; jalur yang ditolak. Jalur seperti D:\Apps\Larasan ikut ditolak: itu
    ; benar dan aman, dan pengguna melihat sebabnya.
    ; Jalur yang memuat ".." ditolak lebih dulu. Perbandingan teks saja tidak
    ; cukup: C:\Users\bob\AppData\Local\..\Roaming\Larasan lolos kedua syarat
    ; karena awalnya cocok dengan $LOCALAPPDATA, padahal Windows menormalkannya
    ; jadi %APPDATA%\Larasan - folder data pengguna, bukan folder program.
    ; Setelah itu jalurnya dinormalkan dengan GetFullPathName, dan syarat izin
    ; diperiksa pada jalur yang sudah dinormalkan.
    StrCpy $R8 0
    StrLen $R2 $INSTDIR
    larasan_cari_titik_titik:
      ${If} $R8 >= $R2
        Goto larasan_titik_selesai
      ${EndIf}
      StrCpy $R3 $INSTDIR 2 $R8
      ${If} $R3 == ".."
        StrCpy $R9 -1
        Goto larasan_titik_selesai
      ${EndIf}
      IntOp $R8 $R8 + 1
      Goto larasan_cari_titik_titik
    larasan_titik_selesai:

    ${If} $R9 == -1
      DetailPrint "Larasan: $INSTDIR contains a parent folder reference (..), so no files were removed."
      MessageBox MB_OK|MB_ICONEXCLAMATION "Larasan did not remove the install folder: $\r$\n$INSTDIR$\r$\n$\r$\nThe path contains a parent folder reference (..). Larasan never removes a folder whose path was not written out in full. Remove this folder yourself if you are sure it is the Larasan program folder." /SD IDOK
      Goto larasan_selesai_hapus
    ${EndIf}

    ; Jalur dinormalkan sebelum diperiksa: Windows mengartikan pemisah ganda,
    ; titik, dan ".." dengan caranya sendiri, dan pemeriksaan harus memakai
    ; arti yang sama dengan yang dipakai Windows saat menghapus folder.
    ${GetFullPathName} $INSTDIR $R4
    StrCpy $INSTDIR $R4

    StrCpy $R9 0

    StrLen $R2 "$LOCALAPPDATA\"
    StrCpy $R5 $INSTDIR $R2
    ${If} $R5 == "$LOCALAPPDATA\"
      StrCpy $R9 1
    ${EndIf}

    StrLen $R2 "$PROGRAMFILES\"
    StrCpy $R5 $INSTDIR $R2
    ${If} $R5 == "$PROGRAMFILES\"
      StrCpy $R9 1
    ${EndIf}

    StrLen $R2 "$PROGRAMFILES64\"
    StrCpy $R5 $INSTDIR $R2
    ${If} $R5 == "$PROGRAMFILES64\"
      StrCpy $R9 1
    ${EndIf}

    ; Nama folder terakhir: bagian sesudah pemisah terakhir.
    StrLen $R2 $INSTDIR
    StrCpy $R1 $R2
    larasan_cari_pemisah:
      ${If} $R1 <= 0
        Goto larasan_dapat_nama
      ${EndIf}
      IntOp $R1 $R1 - 1
      StrCpy $R3 $INSTDIR 1 $R1
      ${If} $R3 == "\"
        Goto larasan_dapat_nama
      ${EndIf}
      Goto larasan_cari_pemisah
    larasan_dapat_nama:
    IntOp $R1 $R1 + 1
    StrCpy $R7 $INSTDIR "" $R1

    ${If} $R9 == 1
    ${AndIf} "${PRODUCTNAME}" != ""
    ${AndIf} $R7 == "${PRODUCTNAME}"
      ; Seluruh folder pemasangan, bukan hanya berkas versi ini: pemasangan di
      ; atas versi lama meninggalkan berkas versi lama yang tidak dikenal
      ; uninstaller baru. Data pengguna ada di luar folder ini
      ; (Documents\Larasan dan %APPDATA%\Larasan), jadi tidak ada yang hilang.
      RMDir /r "$INSTDIR"
    ${Else}
      DetailPrint "Larasan: $INSTDIR is not inside $LOCALAPPDATA or $PROGRAMFILES with the folder name ${PRODUCTNAME}, so no files were removed."
      MessageBox MB_OK|MB_ICONEXCLAMATION "Larasan did not remove the install folder: $\r$\n$INSTDIR$\r$\n$\r$\nLarasan only removes a folder that sits inside your local application data folder or Program Files and is named ${PRODUCTNAME}. Remove this folder yourself if you are sure it is the Larasan program folder." /SD IDOK
    ${EndIf}
    larasan_selesai_hapus:
  ${EndIf}
!macroend

; P4: autostart pengguna harus selamat saat memperbarui.
;
; Berkas state v0.1.14 tidak punya autostart_app, jadi aplikasi baru membacanya
; sebagai None. Kalau uninstaller lama sudah menghapus entri Run lebih dulu,
; aplikasi baru melihat autostart mati dan menyimpan niat "dimatikan" untuk
; selamanya. Karena itu installer membaca entri Run LAMA sebelum apa pun
; berjalan, lalu menuliskannya kembali sesudah pemasangan. Aplikasi baru
; membaca entri yang sudah dipulihkan itu, bukan keadaan kosong.
Var LarasanRunLama
Var LarasanRunAda

!macro NSIS_HOOK_ONINIT
  StrCpy $LarasanRunAda "0"
  StrCpy $LarasanRunLama ""
  ClearErrors
  ReadRegStr $LarasanRunLama HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${IfNot} ${Errors}
    ${If} $LarasanRunLama != ""
      StrCpy $LarasanRunAda "1"
      DetailPrint "Larasan: autostart entry found and will be restored after the install."
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $LarasanRunAda == "1"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" "$LarasanRunLama"
    DetailPrint "Larasan: autostart entry restored."
  ${EndIf}
!macroend
