       IDENTIFICATION DIVISION.
       PROGRAM-ID. ALLHEX.
      * ALL with a hex literal repeats the bytes it stands for (issue 31).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 DASHES PIC X(5) VALUE ALL X"2D".
       01 PAIRS PIC X(5).
       PROCEDURE DIVISION.
           DISPLAY "[" DASHES "]"
           MOVE ALL X"2B3D" TO PAIRS
           DISPLAY "[" PAIRS "]"
           STOP RUN.
