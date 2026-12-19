// The names the phone shows for the box (Teensyduino takes these over its defaults).

#include "usb_names.h"

#define PRODUCT_NAME {'F', 'a', 'd', 'e', 's', ' ', 'b', 'r', 'i', 'd', 'g', 'e'}
#define PRODUCT_NAME_LEN 12
#define MANUFACTURER_NAME {'F', 'a', 'd', 'e', 's'}
#define MANUFACTURER_NAME_LEN 5

struct usb_string_descriptor_struct usb_string_product_name = {
    2 + PRODUCT_NAME_LEN * 2, 3, PRODUCT_NAME};

struct usb_string_descriptor_struct usb_string_manufacturer_name = {
    2 + MANUFACTURER_NAME_LEN * 2, 3, MANUFACTURER_NAME};
