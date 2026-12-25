# Draws assets/icons/new_win.ico: the four panes of the Start button on a dark
# tile, so that they are seen on a light page too. Run it after a change of the
# mark and commit the result, a build only takes the finished file.
Add-Type -AssemblyName System.Drawing
$ErrorActionPreference = 'Stop'

function New-Round([double]$x, [double]$y, [double]$side, [double]$radius) {
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    $d = 2 * $radius
    $far = $side - $d
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $far, $y, $d, $d, 270, 90)
    $path.AddArc($x + $far, $y + $far, $d, $d, 0, 90)
    $path.AddArc($x, $y + $far, $d, $d, 90, 90)
    $path.CloseFigure()
    $path
}

function New-Shade([double[]]$line, [string[]]$pair) {
    $from = New-Object Drawing.PointF $line[0], $line[1]
    $to = New-Object Drawing.PointF $line[2], $line[3]
    $colors = $pair | ForEach-Object { [Drawing.ColorTranslator]::FromHtml($_) }
    $brush = New-Object Drawing.Drawing2D.LinearGradientBrush $from, $to, $colors[0], $colors[1]
    $brush.WrapMode = 'TileFlipXY'
    $brush
}

function New-Picture([int]$side) {
    $picture = New-Object Drawing.Bitmap $side, $side, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($picture)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'Half'
    $g.FillPath((New-Shade 0, 0, 0, $side '#3f4159', '#1a1b28'), (New-Round 0 0 $side ($side / 4)))
    # A light rim as on the other icons of the design.
    $rim = [Math]::Max(1, $side * 1.6 / 78)
    $pen = New-Object Drawing.Pen ([Drawing.Color]::FromArgb(51, 255, 255, 255)), $rim
    $g.DrawPath($pen, (New-Round ($rim / 2) ($rim / 2) ($side - $rim) (($side / 4) - $rim / 2)))
    # Whole pixels keep the panes sharp in a small icon.
    $pane = [Math]::Round($side * 0.2425)
    $gap = [Math]::Max(2, 2 * [Math]::Round($pane * 0.12))
    $start = ($side - 2 * $pane - $gap) / 2
    $colors = ('#f1edff', '#bcadff'), ('#fefeff', '#eee9ff'), ('#b6dfff', '#8f86ff'), ('#d6c4ff', '#9f8bff')
    foreach ($n in 0..3) {
        $x = $start + ($n % 2) * ($pane + $gap)
        $y = $start + [Math]::Floor($n / 2) * ($pane + $gap)
        $shade = New-Shade $x, $y, ($x + $pane * 0.817), ($y + $pane * 1.128) $colors[$n]
        $g.FillPath($shade, (New-Round $x $y $pane ($pane * 0.217)))
    }
    $g.Dispose()
    $picture
}

# The pixels of one size as an icon file keeps them.
function Get-Entry([Drawing.Bitmap]$picture) {
    $side = $picture.Width
    $out = New-Object IO.MemoryStream
    if ($side -eq 256) {
        $picture.Save($out, [Drawing.Imaging.ImageFormat]::Png)
        return , $out.ToArray()
    }
    $writer = New-Object IO.BinaryWriter $out
    foreach ($n in 40, $side, (2 * $side)) { $writer.Write([int]$n) }
    foreach ($n in 1, 32) { $writer.Write([int16]$n) }
    foreach ($n in 1..6) { $writer.Write([int]0) }
    foreach ($y in ($side - 1)..0) {
        foreach ($x in 0..($side - 1)) { $writer.Write($picture.GetPixel($x, $y).ToArgb()) }
    }
    # The old mask of one bit stays empty, the pixels have their own opacity.
    $writer.Write((New-Object byte[] ($side * 4 * [Math]::Ceiling($side / 32))))
    , $out.ToArray()
}

$sides = 16, 20, 24, 32, 40, 48, 64, 128, 256
$entries = foreach ($side in $sides) { , (Get-Entry (New-Picture $side)) }
$out = New-Object IO.MemoryStream
$writer = New-Object IO.BinaryWriter $out
foreach ($n in 0, 1, $sides.Count) { $writer.Write([int16]$n) }
$at = 6 + 16 * $sides.Count
foreach ($n in 0..($sides.Count - 1)) {
    foreach ($byte in ($sides[$n] % 256), ($sides[$n] % 256), 0, 0) { $writer.Write([byte]$byte) }
    foreach ($word in 1, 32) { $writer.Write([int16]$word) }
    foreach ($size in $entries[$n].Length, $at) { $writer.Write([int]$size) }
    $at += $entries[$n].Length
}
foreach ($entry in $entries) { $writer.Write([byte[]]$entry) }
$file = Join-Path $PSScriptRoot '..\assets\icons\new_win.ico'
[IO.File]::WriteAllBytes([IO.Path]::GetFullPath($file), $out.ToArray())
'{0} sizes, {1} bytes' -f $sides.Count, $out.Length
