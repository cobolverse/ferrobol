       IDENTIFICATION DIVISION.
       PROGRAM-ID. POWER.
      * x ** n with a whole-number literal exponent (issue 6).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 P PIC 9(5).
       01 B PIC 9 VALUE 3.
       01 F PIC 9V99.
       PROCEDURE DIVISION.
           COMPUTE P = 2 ** 10.
           DISPLAY P.
           COMPUTE P = B ** 2 + 1.
           DISPLAY P.
           COMPUTE P = (B + 1) ** 3.
           DISPLAY P.
           COMPUTE P = B ** 0.
           DISPLAY P.
           COMPUTE F = 2 ** -2.
           DISPLAY F.
           COMPUTE P = 2 * 3 ** 2.
           DISPLAY P.
           STOP RUN.
