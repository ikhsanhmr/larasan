# Mengukur RAM idle Larasan di Windows. Jalankan di PowerShell.
# Angka inilah yang harus dilaporkan, bukan perkiraan.

param(
    [string]$ExePath = ".\larasan.exe",
    [int]$SettleSeconds = 30,
    [int]$Samples = 5,
    [int]$IntervalSeconds = 10
)

if (-not (Test-Path $ExePath)) {
    Write-Error "Tidak menemukan $ExePath. Jalankan dari folder hasil build, atau isi -ExePath."
    exit 1
}

$process = Start-Process -FilePath $ExePath -PassThru
Write-Host "Menunggu $SettleSeconds detik supaya aplikasi idle..."
Start-Sleep -Seconds $SettleSeconds

$results = @()
for ($i = 1; $i -le $Samples; $i++) {
    $target = Get-Process -Id $process.Id -ErrorAction SilentlyContinue
    if (-not $target) {
        Write-Error "Proses sudah berhenti sebelum pengukuran selesai."
        exit 1
    }
    $webview = Get-Process -Name "msedgewebview2" -ErrorAction SilentlyContinue |
        Where-Object { $_.Parent.Id -eq $process.Id }

    $privateMb = [math]::Round($target.PrivateMemorySize64 / 1MB, 1)
    $workingSetMb = [math]::Round($target.WorkingSet64 / 1MB, 1)
    $results += [pscustomobject]@{
        Sample = $i
        PrivateMB = $privateMb
        WorkingSetMB = $workingSetMb
        WebView2Count = ($webview | Measure-Object).Count
    }
    Start-Sleep -Seconds $IntervalSeconds
}

$results | Format-Table -AutoSize

$avgPrivate = [math]::Round(($results | Measure-Object -Property PrivateMB -Average).Average, 1)
$avgWorkingSet = [math]::Round(($results | Measure-Object -Property WorkingSetMB -Average).Average, 1)
Write-Host ""
Write-Host "Rata-rata Private: $avgPrivate MB"
Write-Host "Rata-rata Working Set: $avgWorkingSet MB"
Write-Host "Catatan: proses msedgewebview2 (WebView2) punya RAM sendiri dan tidak dihitung di atas."
Write-Host "Tutup jendela aplikasi lewat tray (Keluar) setelah pengukuran."

$answer = Read-Host "Tutup Larasan sekarang? (y/n)"
if ($answer -eq "y") {
    Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
}
