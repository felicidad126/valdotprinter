/*
 * mkraster: wraps raw RGB pages in a CUPS raster stream whose page header comes from a PPD,
 * so the same pixels can be fed to hpcups and to ValPrinter's encoder.
 *
 *   mkraster PPD PAGESIZE MEDIATYPE OUTPUTMODE COLORMODEL IN.rgb PAGES OUT.ras
 *
 * The header is what libcups' cupsRasterInterpretPPD() computes for the chosen options.
 * Its geometry is printed on stdout as key=value pairs, so the caller can check that
 * ValPrinter lays the page out the same way.
 */

#include <cups/cups.h>
#include <cups/ppd.h>
#include <cups/raster.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    if (argc != 9) {
        fprintf(stderr, "usage: %s PPD PAGESIZE MEDIATYPE OUTPUTMODE COLORMODEL IN.rgb PAGES OUT.ras\n", argv[0]);
        return 2;
    }

    ppd_file_t *ppd = ppdOpenFile(argv[1]);
    if (!ppd) {
        fprintf(stderr, "cannot open PPD %s\n", argv[1]);
        return 1;
    }
    ppdMarkDefaults(ppd);

    cups_option_t *options = NULL;
    int num_options = 0;
    num_options = cupsAddOption("PageSize", argv[2], num_options, &options);
    num_options = cupsAddOption("OutputMode", argv[4], num_options, &options);
    num_options = cupsAddOption("ColorModel", argv[5], num_options, &options);
    num_options = cupsAddOption("MediaType", argv[3], num_options, &options);
    cupsMarkOptions(ppd, num_options, options);

    cups_page_header2_t h;
    if (cupsRasterInterpretPPD(&h, ppd, num_options, options, NULL)) {
        fprintf(stderr, "cupsRasterInterpretPPD: %s\n", cupsRasterErrorString());
        return 1;
    }

    printf("width=%u\nheight=%u\nbytes_per_line=%u\nhres=%u\nvres=%u\n",
           h.cupsWidth, h.cupsHeight, h.cupsBytesPerLine, h.HWResolution[0], h.HWResolution[1]);
    printf("page_w=%u\npage_h=%u\nbbox=%u,%u,%u,%u\n", h.PageSize[0], h.PageSize[1],
           h.ImagingBoundingBox[0], h.ImagingBoundingBox[1], h.ImagingBoundingBox[2],
           h.ImagingBoundingBox[3]);
    printf("pcl_id=%u\nrow_step=%u\noutput_type=%s\nmedia_type=%u\nmedia_position=%u\n",
           h.cupsInteger[0], h.cupsRowStep, h.OutputType, h.cupsMediaType, h.MediaPosition);
    printf("color_space=%u\nbits_per_color=%u\n", h.cupsColorSpace, h.cupsBitsPerColor);

    if (h.cupsColorSpace != CUPS_CSPACE_RGB || h.cupsBitsPerColor != 8 ||
        h.cupsBytesPerLine != h.cupsWidth * 3) {
        fprintf(stderr, "expected 8-bit RGB rows\n");
        return 1;
    }

    FILE *in = fopen(argv[6], "rb");
    if (!in) {
        perror(argv[6]);
        return 1;
    }
    int out_fd = open(argv[8], O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (out_fd < 0) {
        perror(argv[8]);
        return 1;
    }
    cups_raster_t *ras = cupsRasterOpen(out_fd, CUPS_RASTER_WRITE_COMPRESSED);
    unsigned char *row = malloc(h.cupsBytesPerLine);
    int pages = atoi(argv[7]);

    for (int p = 0; p < pages; p++) {
        if (!cupsRasterWriteHeader2(ras, &h)) {
            fprintf(stderr, "cupsRasterWriteHeader2 failed\n");
            return 1;
        }
        for (unsigned y = 0; y < h.cupsHeight; y++) {
            if (fread(row, 1, h.cupsBytesPerLine, in) != h.cupsBytesPerLine) {
                fprintf(stderr, "%s is short: page %d row %u\n", argv[6], p + 1, y);
                return 1;
            }
            cupsRasterWritePixels(ras, row, h.cupsBytesPerLine);
        }
    }
    if (fgetc(in) != EOF) {
        fprintf(stderr, "%s has bytes left over\n", argv[6]);
        return 1;
    }

    cupsRasterClose(ras);
    close(out_fd);
    fclose(in);
    free(row);
    ppdClose(ppd);
    return 0;
}
