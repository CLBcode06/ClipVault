$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$ui = Join-Path $PSScriptRoot "ui"
New-Item -ItemType Directory -Force -Path $ui | Out-Null

function New-Bitmap([int]$W,[int]$H,[string]$Name,[string]$Background,[scriptblock]$Paint) {
  function global:Fill-Round($graphics,[string]$color,[int]$x,[int]$y,[int]$w,[int]$h,[int]$r) {
    $path = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d = 2*$r
    $path.AddArc($x,$y,$d,$d,180,90); $path.AddArc($x+$w-$d,$y,$d,$d,270,90)
    $path.AddArc($x+$w-$d,$y+$h-$d,$d,$d,0,90); $path.AddArc($x,$y+$h-$d,$d,$d,90,90)
    $path.CloseFigure()
    $brush = [System.Drawing.SolidBrush]::new([System.Drawing.ColorTranslator]::FromHtml($color))
    $graphics.FillPath($brush,$path); $brush.Dispose(); $path.Dispose()
  }
  $bmp = [System.Drawing.Bitmap]::new($W,$H,[System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.Clear([System.Drawing.ColorTranslator]::FromHtml($Background))
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  & $Paint $g
  $g.Dispose()
  $bmp.Save((Join-Path $ui $Name),[System.Drawing.Imaging.ImageFormat]::Bmp)
  $bmp.Dispose()
}
function New-Card([string]$name,[int]$w,[int]$h) {
  New-Bitmap ($w * 2) ($h * 2) $name "#111318" {
    param($g)
    Fill-Round $g "#1A1D27" 0 0 ($w*2-1) ($h*2-1) 20
    $pen = [System.Drawing.Pen]::new([System.Drawing.ColorTranslator]::FromHtml("#303440"),2)
    $path = [System.Drawing.Drawing2D.GraphicsPath]::new()
    $d = 40
    $path.AddArc(1,1,$d,$d,180,90); $path.AddArc($w*2-$d-1,1,$d,$d,270,90)
    $path.AddArc($w*2-$d-1,$h*2-$d-1,$d,$d,0,90); $path.AddArc(1,$h*2-$d-1,$d,$d,90,90)
    $path.CloseFigure(); $g.DrawPath($pen,$path); $path.Dispose(); $pen.Dispose()
  }.GetNewClosure()
}
New-Card "card_welcome.bmp" 502 106
New-Card "card_path.bmp" 504 72
New-Card "card_check.bmp" 504 80

New-Bitmap 224 88 "btn_primary.bmp" "#111318" { param($g) Fill-Round $g "#F7A43A" 0 0 223 87 14 }
New-Bitmap 224 88 "btn_primary_hover.bmp" "#111318" { param($g) Fill-Round $g "#FFC066" 0 0 223 87 14 }
New-Bitmap 224 88 "btn_ghost.bmp" "#111318" {
  param($g)
  Fill-Round $g "#111318" 0 0 223 87 14
  $p=[System.Drawing.Pen]::new([System.Drawing.ColorTranslator]::FromHtml("#3A3E48"),2)
  $path=[System.Drawing.Drawing2D.GraphicsPath]::new()
  $path.AddArc(1,1,28,28,180,90); $path.AddArc(195,1,28,28,270,90)
  $path.AddArc(195,59,28,28,0,90); $path.AddArc(1,59,28,28,90,90)
  $path.CloseFigure(); $g.DrawPath($p,$path); $path.Dispose(); $p.Dispose()
}
New-Bitmap 224 88 "btn_ghost_hover.bmp" "#111318" {
  param($g)
  Fill-Round $g "#242832" 0 0 223 87 14
  $p=[System.Drawing.Pen]::new([System.Drawing.ColorTranslator]::FromHtml("#4A5060"),2)
  $path=[System.Drawing.Drawing2D.GraphicsPath]::new()
  $path.AddArc(1,1,28,28,180,90); $path.AddArc(195,1,28,28,270,90)
  $path.AddArc(195,59,28,28,0,90); $path.AddArc(1,59,28,28,90,90)
  $path.CloseFigure(); $g.DrawPath($p,$path); $path.Dispose(); $p.Dispose()
}
foreach ($spec in @(@("check_off.bmp",$false),@("check_on.bmp",$true))) {
  $name=[string]$spec[0]; $checked=[bool]$spec[1]
  $paint = {
    param($g)
    $fill=if($checked){"#F7A43A"}else{"#111318"}
    $edge=if($checked){"#F7A43A"}else{"#626875"}
    Fill-Round $g $fill 2 2 36 36 8
    $p=[System.Drawing.Pen]::new([System.Drawing.ColorTranslator]::FromHtml($edge),2)
    $path=[System.Drawing.Drawing2D.GraphicsPath]::new()
    $path.AddArc(2,2,16,16,180,90); $path.AddArc(22,2,16,16,270,90)
    $path.AddArc(22,22,16,16,0,90); $path.AddArc(2,22,16,16,90,90)
    $path.CloseFigure(); $g.DrawPath($p,$path); $path.Dispose(); $p.Dispose()
    if($checked) {
      $p=[System.Drawing.Pen]::new([System.Drawing.ColorTranslator]::FromHtml("#111318"),4)
      $pts=[System.Drawing.Point[]]@([System.Drawing.Point]::new(10,20),[System.Drawing.Point]::new(16,26),[System.Drawing.Point]::new(30,12))
      $g.DrawLines($p,$pts); $p.Dispose()
    }
  }.GetNewClosure()
  New-Bitmap 40 40 $name "#111318" $paint
}
New-Bitmap 112 112 "done.bmp" "#111318" {
  param($g)
  $b=[System.Drawing.SolidBrush]::new([System.Drawing.ColorTranslator]::FromHtml("#3A2A18"))
  $g.FillEllipse($b,4,4,104,104); $b.Dispose()
  $p=[System.Drawing.Pen]::new([System.Drawing.ColorTranslator]::FromHtml("#F7A43A"),6)
  $g.DrawEllipse($p,4,4,104,104)
  $pts=[System.Drawing.Point[]]@([System.Drawing.Point]::new(30,58),[System.Drawing.Point]::new(48,76),[System.Drawing.Point]::new(84,36))
  $g.DrawLines($p,$pts); $p.Dispose()
}
$iconPath=Join-Path $PSScriptRoot "..\assets\clipvault.ico"
$ico=[System.Drawing.Icon]::new($iconPath,[System.Drawing.Size]::new(36,36))
$logo=$ico.ToBitmap()
$logo.Save((Join-Path $ui "logo.bmp"),[System.Drawing.Imaging.ImageFormat]::Bmp)
$logo.Dispose(); $ico.Dispose()
Write-Host "Generated installer UI bitmaps in $ui"
