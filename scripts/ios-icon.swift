// Makes the iOS home-screen icon from the app's own icon: the artwork's
// transparent margin is cut off and the rounded corners are filled with the
// artwork's own edge colour, so the square is opaque and full-bleed (iOS
// rounds the corners itself). Usage: swift ios-icon.swift <in.png> <out.png>
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count == 3,
      let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: args[1]) as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
else {
    FileHandle.standardError.write(Data("usage: ios-icon.swift <in.png> <out.png>\n".utf8))
    exit(2)
}

let (width, height) = (image.width, image.height)
let space = CGColorSpaceCreateDeviceRGB()
var pixels = [UInt8](repeating: 0, count: width * height * 4)
let info = CGImageAlphaInfo.premultipliedLast.rawValue
let read = CGContext(data: &pixels, width: width, height: height, bitsPerComponent: 8,
                     bytesPerRow: width * 4, space: space, bitmapInfo: info)!
read.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))

// The opaque area's box.
var (minX, minY, maxX, maxY) = (width, height, 0, 0)
for y in 0..<height {
    for x in 0..<width where pixels[(y * width + x) * 4 + 3] > 200 {
        minX = min(minX, x); maxX = max(maxX, x)
        minY = min(minY, y); maxY = max(maxY, y)
    }
}
let side = min(maxX - minX, maxY - minY) + 1
// The edge colour: just inside the middle of the bottom edge.
let probe = ((maxY - 3) * width + (minX + maxX) / 2) * 4
let fill = (CGFloat(pixels[probe]) / 255, CGFloat(pixels[probe + 1]) / 255, CGFloat(pixels[probe + 2]) / 255)

let out = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                    space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
out.setFillColor(red: fill.0, green: fill.1, blue: fill.2, alpha: 1)
out.fill(CGRect(x: 0, y: 0, width: side, height: side))
if let crop = image.cropping(to: CGRect(x: minX, y: minY, width: side, height: side)) {
    out.draw(crop, in: CGRect(x: 0, y: 0, width: side, height: side))
}
guard let result = out.makeImage(),
      let target = CGImageDestinationCreateWithURL(URL(fileURLWithPath: args[2]) as CFURL,
                                                   UTType.png.identifier as CFString, 1, nil)
else { exit(1) }
CGImageDestinationAddImage(target, result, nil)
exit(CGImageDestinationFinalize(target) ? 0 : 1)
