; Hook uninstaller Larasan.
;
; Uninstaller bawaan Tauri menghapus folder pemasangan. Proyek pengguna dan
; data sengaja disimpan di luar folder itu (%APPDATA%\Larasan dan
; Documents\Larasan\www), jadi hook ini TIDAK menghapus apa pun: ia hanya
; memberi tahu pengguna di mana pekerjaannya berada.
;
; Nomor 1 antrean: CA lokal mkcert. CA itu dipasang Larasan sendiri (dengan
; "mkcert -install") ke trust store Windows, jadi ia harus dicabut saat
; pencopotan - tetapi hanya kalau Larasan yang memasangnya dan tidak ada
; salinan Larasan lain di mesin yang memakai CA yang sama. Seluruh
; keputusannya ada di larasan-core (copot.rs) dan diuji di sana; hook ini
; hanya memanggil aplikasi dan membaca kode keluarnya, karena NSIS tidak bisa
; dijalankan di mesin pengembangan.
;
; Kode keluar "--cabut-ca": 0 dicabut atau tidak ada yang perlu dicabut,
; 1 gagal (pengguna diberi satu kalimat cara mencabut sendiri),
; 3 sengaja dibiarkan karena ada salinan Larasan lain.
Var LarasanCaGagal
Var LarasanCaDilewati
Var LarasanHostsGagal
Var LarasanHapusGagal

; Berkas ini sengaja TIDAK memakai macro FileFunc (GetFullPathName dan
; kawan-kawannya). Berkas hook dimuat di dalam badan macro NSIS, dan definisi
; macro FileFunc yang di-include dari sini masuk ke lingkup yang salah: build
; installer gagal dengan "macro named GetFullPathName not found" pada ketiga
; percobaan. Normalisasi jalur di bawah dikerjakan dengan instruksi NSIS biasa.

!macro NSIS_HOOK_PREUNINSTALL
  ; Pembaruan menjalankan uninstaller lama dengan $UpdateMode = 1. Mencabut CA
  ; di tengah pembaruan akan mematikan HTTPS semua situs sampai CA dipasang
  ; ulang, jadi pencabutan hanya terjadi pada pencopotan sungguhan.
  ${If} $UpdateMode <> 1
    StrCpy $LarasanCaGagal "0"
    StrCpy $LarasanCaDilewati "0"
    IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 larasan_ca_tanpa_program
      DetailPrint "Larasan: revoking the local certificate authority that Larasan installed, if no other copy of Larasan uses it."
      ClearErrors
      ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --cabut-ca' $R0
      ${If} ${Errors}
        StrCpy $LarasanCaGagal "1"
        DetailPrint "Larasan: the application could not be started to revoke the local certificate authority. The uninstall continues."
      ${ElseIf} $R0 == 1
        StrCpy $LarasanCaGagal "1"
        DetailPrint "Larasan: the local certificate authority could not be revoked (exit code $R0). The uninstall continues."
      ${ElseIf} $R0 == 3
        StrCpy $LarasanCaDilewati "1"
        DetailPrint "Larasan: another copy of Larasan is installed on this machine, so the local certificate authority is left in place."
      ${EndIf}
      Goto larasan_ca_selesai
    larasan_ca_tanpa_program:
      StrCpy $LarasanCaGagal "1"
      DetailPrint "Larasan: the application file is missing, so the local certificate authority could not be revoked. The uninstall continues."
    larasan_ca_selesai:

    ; Nomor 2 antrean: blok hosts milik salinan ini dibuang. Tanpa ini nama
    ; situs terus menunjuk ke mesin lokal padahal Apache-nya sudah tidak ada.
    ; Yang dibuang hanya blok beridentitas yang tercatat di state; blok salinan
    ; lain dan baris pengguna dibiarkan byte demi byte. Gagal di sini tidak
    ; menggagalkan pencopotan, tetapi diberitahukan di akhir.
    StrCpy $LarasanHostsGagal "0"
    IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 larasan_hosts_tanpa_program
      ClearErrors
      ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --copot-hosts' $R0
      ${If} ${Errors}
        StrCpy $LarasanHostsGagal "1"
        DetailPrint "Larasan: the application could not be started to remove the hosts block. The uninstall continues."
      ${ElseIf} $R0 != 0
        StrCpy $LarasanHostsGagal "1"
        DetailPrint "Larasan: the hosts block could not be removed (exit code $R0). The uninstall continues."
      ${EndIf}
      Goto larasan_hosts_selesai
    larasan_hosts_tanpa_program:
      StrCpy $LarasanHostsGagal "1"
      DetailPrint "Larasan: the application file is missing, so the hosts block could not be removed."
    larasan_hosts_selesai:

    ; Nomor 3 antrean: kotak "Delete app data". Yang dihapus adalah daftar yang
    ; tertulis di halaman konfirmasi, dan daftarnya dihitung aplikasi dari
    ; folder yang benar-benar dipakai salinan ini: folder data bisa dipindah
    ; lewat home.txt, jadi jalur baku di skrip ini belum tentu jalurnya.
    ; Dipanggil di sini karena berkas aplikasinya masih ada; di akhir Section
    ; Uninstall berkas itu sudah dihapus.
    StrCpy $LarasanHapusGagal "0"
    ${If} $DeleteAppDataCheckboxState = 1
      IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 larasan_hapus_tanpa_program
        ClearErrors
        ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --hapus-data' $R0
        ${If} ${Errors}
          StrCpy $LarasanHapusGagal "1"
          DetailPrint "Larasan: the application could not be started to delete app data."
        ${ElseIf} $R0 != 0
          StrCpy $LarasanHapusGagal "1"
          DetailPrint "Larasan: some app data could not be deleted (exit code $R0). The uninstall continues."
        ${EndIf}
        Goto larasan_hapus_selesai
      larasan_hapus_tanpa_program:
        ; Aplikasi sudah tidak ada, jadi hanya jalur baku yang bisa dihapus.
        ; Folder data yang dipindah tidak bisa ditemukan dari sini.
        RmDir /r "$APPDATA\Larasan"
        RmDir /r "$PROFILE\Documents\Larasan\www"
        DetailPrint "Larasan: the application file is missing, so only the default data folders were removed."
      larasan_hapus_selesai:
    ${EndIf}
  ${EndIf}

  ; /SD IDOK wajib: tanpa itu "setup.exe /S" menunggu klik yang tidak akan
  ; datang, dan pencopotan senyap menggantung.
  MessageBox MB_OK "Larasan keeps your work:$\r$\n$\r$\nProjects: $PROFILE\Documents\Larasan\www$\r$\nSettings, data and site certificates: $APPDATA\Larasan$\r$\nVhost backups: $APPDATA\Larasan\vhost-backup$\r$\n$\r$\nThe uninstaller removes the Larasan program files and the downloaded servers in $INSTDIR\bin. It leaves your projects, your settings and the vhost backups in place.$\r$\n$\r$\nTwo certificates are involved, and they are not the same thing.$\r$\nThe local certificate authority that Larasan added to the Windows trust store with mkcert -install is revoked now, but only if Larasan installed it on this machine and no other copy of Larasan is installed.$\r$\nThe certificates for your sites are separate files in $APPDATA\Larasan\certs (or in the data folder you moved them to). They stay unless you ticked Delete app data." /SD IDOK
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

    ; Jalur dirapikan sebelum diperiksa. $INSTDIR dari Tauri sudah absolut, dan
    ; jalur yang memuat ".." sudah ditolak di atas, jadi yang tersisa hanya
    ; akhiran garis miring: $INSTDIR = "C:\Apps\Larasan\" membuat
    ; perbandingan awalan "$LOCALAPPDATA\" di bawah meleset padahal foldernya
    ; sama. Dirapikan dengan instruksi NSIS biasa, tanpa macro FileFunc.
    StrCpy $R4 $INSTDIR
    larasan_rapikan_akhiran:
      StrCpy $R5 $R4 1 -1
      StrCmp $R5 "\" 0 larasan_akhiran_selesai
      StrLen $R6 $R4
      ; "C:\" jangan dipangkas jadi "C:".
      IntCmp $R6 3 larasan_akhiran_selesai larasan_akhiran_selesai
      StrCpy $R4 $R4 -1
      Goto larasan_rapikan_akhiran
    larasan_akhiran_selesai:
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

    ; Kegagalan mencabut CA tidak menggagalkan pencopotan, tetapi tidak boleh
    ; diam: satu kalimat berisi cara mencabutnya sendiri, sesudah semua berkas
    ; program hilang (jadi tidak bisa menunjuk berkas mkcert).
    ${If} $LarasanCaGagal == "1"
      MessageBox MB_OK "The local certificate authority that Larasan installed is still trusted by Windows: to remove it yourself, open certmgr.msc, open Trusted Root Certification Authorities > Certificates, and delete the mkcert entry." /SD IDOK
    ${EndIf}
    ${If} $LarasanHapusGagal == "1"
      MessageBox MB_OK "Some of the app data could not be deleted. The folders listed on the confirmation page may still be on this disk; remove them yourself if you want them gone." /SD IDOK
    ${EndIf}
    ${If} $LarasanHostsGagal == "1"
      MessageBox MB_OK "The hosts file still lists the site names that Larasan added. To remove them yourself, open $WINDIR\System32\drivers\etc\hosts as Administrator and delete the lines between the Larasan markers." /SD IDOK
    ${EndIf}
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
